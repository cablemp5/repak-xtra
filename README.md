<p align="center">
  <img src=".github/banner.svg" alt="repakxtra" width="560">
</p>

<p align="center">
  <a href="https://github.com/cablemp5/repak-xtra/releases"><img src="https://img.shields.io/github/v/release/cablemp5/repak-xtra?include_prereleases&sort=semver&style=flat-square&color=111111&label=release" alt="Release"></a>
  <a href="https://github.com/cablemp5/repak-xtra/releases"><img src="https://img.shields.io/github/downloads/cablemp5/repak-xtra/total?style=flat-square&color=111111&label=downloads" alt="Downloads"></a>
  <img src="https://img.shields.io/badge/platform-Windows-111111?style=flat-square" alt="Windows">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-111111?style=flat-square" alt="GPL-3.0 license"></a>
  <a href="https://github.com/X-zant/Repak-X"><img src="https://img.shields.io/badge/built%20on-Repak%20X-111111?style=flat-square" alt="Built on Repak X"></a>
</p>

<p align="center">
  <b>A Marvel Rivals mod manager with loadouts, rendered previews, and a mod updater for game patches.</b><br>
  <a href="https://github.com/cablemp5/repak-xtra/releases/latest">Download</a> ·
  <a href="https://cablemp5.github.io/repak-xtra/">Website</a> ·
  <a href="https://cablemp5.github.io/repak-xtra/how-to.html">How-to guides</a> ·
  <a href="#faq">FAQ</a> ·
  <a href="https://discord.gg/C7geHdWBP5">Discord</a>
</p>

<img src=".github/screenshots/loadouts.png" alt="The Loadouts screen with loadouts sorted into Panther Looks, Other Heroes, and More Looks" width="100%">

repakxtra is a fork of **[Repak X](https://github.com/X-zant/Repak-X)** by **Xzant** (backend, founder) and **Saturn**
(frontend), with thanks to **Trumank**, **Krisan Thyme**, **Natimerry**, **amMatt**, and the **Marvel Rivals Modding
Server**. Installing, conflict checks, the Asset Explorer, and the rest of the core are Repak X's work. Please support
the original project.

> [!NOTE]
> repakxtra is unofficial. It is not made by the Repak X team, and not affiliated with NetEase or Marvel.

## Get started

You need Windows 10 or 11 and Marvel Rivals.

1. Download the file ending in `-windows-setup.exe` from the [newest release](https://github.com/cablemp5/repak-xtra/releases/latest).
2. Close Marvel Rivals and run the setup. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**.
3. Click **Set up repakxtra**. It finds the game and installs what mods need.
4. Install a mod (`.pak`, `.zip`, `.rar`, or `.7z`, no need to unzip it) and click **Launch**.

New to mods? The [How-to guides](https://cablemp5.github.io/repak-xtra/how-to.html) walk through setup, your first mod,
loadouts, previews, and the Mod Updater with pictures.

<img src=".github/screenshots/onboarding.png" alt="The first-launch setup saying Modding is set up" width="100%">

> [!WARNING]
> Close the game before you install, switch, or delete mods, or change anything in **Setup**.

## Features

### Loadouts

A loadout is a group of mods behind one switch, like one look for a hero. Turn a whole look on or off with one click,
sort loadouts into collections, and pin one to `Ctrl+1` to `Ctrl+9`. **New > Smart loadouts** sorts the mods you
already have into loadouts for you.

<img src=".github/screenshots/loadout-page.png" alt="A loadout's page with its preview, its mods, and the mods to add" width="100%">

### Previews

Each loadout shows its skin rendered on its hero. **Rotate in 3D** turns it around, dances play with their sound, VFX
mods get a palette of their colors, and **Generate all previews** renders every loadout at once. It is built in, so
there is nothing to install.

### Mod Updater

A game update can break VFX, material, UI, emote, and KO prompt mods. Click the **Mod Updater** button, then **Update**,
and it rebuilds the ticked mods on the new game files. Updated mods keep their names, loadouts, and tags.

<img src=".github/screenshots/mod-updater.png" alt="The Mod Updater with eight mods ticked under Needs an update" width="100%">

### Conflicts and crashes

**Check conflicts** finds mods that change the same files and lets you pick one. After a crash, **See suspects** lists
the mods that may have caused it, and **Find the crashing mod** narrows it down to one.

<img src=".github/screenshots/conflicts.png" alt="Conflicts showing a group of three effects mods with Use this one beside each" width="100%">

### Everything else

- **Library:** filter by hero and type, search in plain words, and get deleted mods back for 7 days.
- **Sounds and KO prompts:** swap game sounds for your own, or recolor a hero's KO prompt, and install the result as a mod.
- **Setup:** the signature bypass, Project Galacta, and **Backups** that restore mods after a Steam verify.

<table>
  <tr>
    <td width="50%"><img src=".github/screenshots/library.png" alt="The Library"><br><sub>Library</sub></td>
    <td width="50%"><img src=".github/screenshots/smart-loadouts.png" alt="Smart loadouts listing the loadouts it found"><br><sub>Smart loadouts</sub></td>
  </tr>
  <tr>
    <td width="50%"><img src=".github/screenshots/setup.png" alt="Mod setup with the signature bypass, Project Galacta, and the preview renderer"><br><sub>Setup</sub></td>
    <td width="50%"><img src=".github/screenshots/settings.png" alt="Settings, Interface"><br><sub>Settings</sub></td>
  </tr>
</table>

Press `F1` in the app for every keyboard shortcut.

## FAQ

<details>
<summary><strong>Is repakxtra safe?</strong></summary>
<br>

repakxtra moves, renames, and switches mod files in the game's `~mods` folder, and **Setup** puts the signature bypass
in `Binaries\Win64`. It does not change the game's own files, run inside the game, or read game memory. The source is
public, releases are built from it, and it has no account, ads, analytics, or telemetry.

The app is not code-signed, so Windows may warn the first time. Each release links its VirusTotal scan. Mods break the
game's terms, and no mod is safe from a ban. Mods that match the anti-cheat notice get a **Ban risk** badge.

</details>

<details>
<summary><strong>What are the signature bypass and Project Galacta?</strong></summary>
<br>

Marvel Rivals only loads files it has signed, so every mod needs the signature bypass. Most skin mods also need
[Project Galacta](https://github.com/0xSaturno/ProjectGalacta), which loads more kinds of mods. **Setup** installs both
in one click and keeps them up to date.

</details>

<details>
<summary><strong>Can I keep Repak X installed too?</strong></summary>
<br>

Yes. Both change the same game files, so repakxtra waits to change mods while Repak X is open and says why.

</details>

<details>
<summary><strong>The game crashed after an update. What now?</strong></summary>
<br>

Open the **Mod Updater** and update the mods it ticks. If it still crashes, use **See suspects** on the crash alert, or
**Find the crashing mod** in **Settings > Crash reports**.

</details>

<details>
<summary><strong>How do I update repakxtra?</strong></summary>
<br>

Updates download by themselves. Click **Restart now** when repakxtra says one is ready, or use **Settings > Updates >
Check now**. Your loadouts and settings carry over.

</details>

<details>
<summary><strong>I found a bug. Where do I report it?</strong></summary>
<br>

Update first, since a newer release may fix it. Then click **Copy setup report** in **Setup** and paste it on
[Discord](https://discord.gg/C7geHdWBP5) with what happened. The report leaves out your folder paths and user name.

</details>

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

There is no plain stable build: an installed copy updates itself from the releases (**Settings > Updates**).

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
$env:SKIP_UASSET_TOOL_BUILD = '1'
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
npm run build
cd ..
$env:SKIP_UASSET_TOOL_BUILD = '1'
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

