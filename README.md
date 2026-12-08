<p align="center">
  <a href="https://creativecommons.org/licenses/by-nc-sa/4.0/">
    <img src="https://licensebuttons.net/l/by-nc-sa/4.0/88x31.png" alt="CC BY-NC-SA 4.0">
  </a>
</p>

# mclaunch

**An offline-first Minecraft: Java Edition launcher written in Rust.**
One portable program, no sign-in, no telemetry, and a clean, themeable interface.

Author: **Karteek Vallabhaneni**

![version](https://img.shields.io/badge/version-1.1.7-5DBB63) ![rust](https://img.shields.io/badge/rust-1.87%2B-orange) ![platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux-lightgrey) [![License: CC BY-NC-SA 4.0](https://img.shields.io/badge/License-CC%20BY--NC--SA%204.0-lightgrey.svg)](https://creativecommons.org/licenses/by-nc-sa/4.0/)

> **Offline mode is for people who own Minecraft: Java Edition.** mclaunch only
> downloads game files from Mojang's official servers and never redistributes
> Mojang or OptiFine files.

---

## 📥 Download

Get the latest build from the [**Releases**](../../releases) page:

| Your computer | File |
|---|---|
| Windows | `mclaunch-windows-x64-v<version>.zip` |
| macOS (M1/M2/M3/M4) | `mclaunch-macos-apple-silicon-v<version>.tar.gz` |
| macOS (Intel) | `mclaunch-macos-intel-v<version>.tar.gz` |
| Linux | `mclaunch-linux-x64-v<version>.tar.gz` |

Put the program in an **empty folder** and run it. Everything (games, Java,
mods, skins) stays in that folder, so it works from a USB stick too.

> The apps aren't signed. **Windows:** click *More info → Run anyway*.
> **macOS:** right-click → **Open** the first time, or run
> `xattr -d com.apple.quarantine mclaunch`.

---

## ✨ What it can do

### 🎮 Play any version
- Every version from `rd-132211` to the newest snapshot, in separate **instances** (each with its own folder, memory, Java and settings).
- Files are SHA-256 checked before launch. After the first download, games launch **fully offline**.
- **Verify / Repair** work on the whole version family: repairing `26.3` also checks `26.3-fabric`, `26.3-forge`…, and repairing a loader version also checks its base version. Everything is checked **one at a time**.
- **Check & repair all** goes through every installed version and fixes the ones that need it.
- Quick-join a saved server or a LAN game from the Play screen.

### ☕ One-click Java (Eclipse Temurin)
- Installs the right Java for your computer (Windows / macOS / Linux, x64 / ARM) from Adoptium, SHA-256 checked.
- **Automatic:** press Play and the Java that version needs (8, 17, 21 or 25) is set up for you.

### 🔎 Browse — Modrinth & CurseForge
Find and install everything in one place, from **Modrinth**, **CurseForge**, or your own computer:

| Content | Where it goes |
|---|---|
| Mods | the instance's `mods/` (required dependencies included) |
| Resource packs | `resourcepacks/` (`texturepacks/` before 1.6) |
| Data packs | the `datapacks/` folder of a world (instance or server) |
| Shader packs | `shaderpacks/` (one click adds Iris/Oculus support) |
| Modpacks | a new instance (`.mrpack`, CurseForge, MultiMC/Prism, plain zips) |
| Plugins | a Paper, Purpur, Folia or Spigot server's `plugins/` |

- **Popular results show straight away**: Modrinth always, and CurseForge too once you add a free [CurseForge API key](https://console.curseforge.com/) in Settings.
- Results are filtered to your instance's Minecraft version and loader. **Versions…** lets you pick an exact version.
- **Progress bars** show how much of each download is done.
- **Cached-Downloads:** every mod, modpack, pack and plugin is kept in a `Cached-Downloads/` folder, sorted by type, Minecraft version and loader, so the same file is **never downloaded twice**.

### 🧩 Mods & modpacks
- Turn mods on or off instantly, check for updates, and import jars.
- **Create your own modpack:** choose the format (Modrinth `.mrpack`, CurseForge `.zip` or plain zip), pick mods (dependencies are added for you) or start from an instance, add configs and resource packs, and save it. Packs work in mclaunch, the Modrinth App, the CurseForge app, Prism and more.

### 🔧 Mod loaders
- **Fabric, Quilt, Forge** (including old versions) and **NeoForge**, installed in one click.
- **OptiFine** (you import the jar, because its licence forbids redistribution).
- **Risugami's ModLoader** for Minecraft Alpha 1.2 – 1.6.x: import the ModLoader zip and mclaunch builds the patched version for you.

### 👤 3D skin editor & characters
- Paint directly on a rotating **3D player model**. Tools include pencil, eraser, fill, colour picker, darken/lighten, mirror painting and undo/redo, on both skin layers.
- Supports **64×64** (classic & slim arms) and **legacy 64×32** skins.
- **🎭 Characters:** 140 ready-made characters (70 boys, 70 girls, Fantasy & Everyday) to play as or edit.
- **Play with your skin:** choose a skin on the Play screen and it's applied in game. The arms are adjusted to fit the model the game uses.
- Import single skins or a **zip of skins**.

### 🖥 Servers & LAN
- Local servers: Vanilla, Paper, Purpur, Folia, Spigot, Fabric, Forge and NeoForge, each with a live console, a `server.properties` editor and a RAM setting.
- LAN games on your network are found automatically.

### 🛡 Your data is safe
- Worlds, mods, configs, screenshots and packs are **never overwritten**.
- Removing something moves it to the **recycle bin**.
- Deleting an instance or server requires typing its name.

---

## 🚫 What it can't do (known issues)

- **macOS: older Minecraft versions don't work properly or don't launch at all.** Newer versions run, but old releases (especially those using LWJGL 2) are unreliable on macOS.
- The apps are **not signed**, so Windows and macOS show a warning the first time (see *Download*).
- **Your custom skin is only visible to you.** Offline accounts have no skin server, so other players see a default skin.
- **CurseForge search needs a free API key.** Without one you can still install by project ID.
- Some CurseForge authors block downloads from other apps. Those files must be downloaded in a browser and imported.
- **ModLoader** and **OptiFine** aren't downloaded for you: you import the file yourself. ModLoader has been tested on 1.5.2. Older Beta/Alpha versions should work the same way but haven't been tested.
- No Microsoft account login: offline profiles only.
- Spigot's BuildTools needs `git` on Linux/macOS.
- The interface is English only for now.

---

## 🚀 Quick start

1. Put `mclaunch` in an empty folder and start it.
2. Choose a username (3–16 letters, digits or `_`) and create an instance.
3. Press **PLAY**. Java is installed automatically if it's missing.

---

## 📁 Folder layout

```
mclaunch(.exe)
config.toml          settings
java/                Java runtimes (Temurin installs land here)
versions/ libraries/ assets/   shared game files
instances/<name>/    one game folder per instance
skins/               your skins (standard PNGs)
servers/<name>/      local servers
Cached-Downloads/    every downloaded mod, modpack, pack and plugin
  mod/<minecraft>/<loader>/…   modpack/<minecraft>/<loader>/…
  plugin/<minecraft>/<server>/…  resourcepack/ datapack/ shaderpack/ …
loaders/             loader installers, imported OptiFine / ModLoader
logs/                launcher and game logs
```

---

## 🛠 Building from source

Requires Rust 1.87+.

```bash
cargo build --release -p mclaunch
```

The program is in `target/release/`. To run the checks and tests:

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```

Every push to `main` builds Windows, Linux and macOS (Apple Silicon and
Intel) with GitHub Actions and publishes a release named after the version in
`Cargo.toml` (for example, `1.1.7` → tag `v1.1.7`, *mclaunch v1.1.7*).

---

## 🧱 Architecture

```
crates/
  core/      paths, config, version models, arguments, instances
  safety/    the guard that protects user data
  download/  downloader, SHA-1/SHA-256 integrity, Temurin installer
  java/      Java discovery, extraction and version matching
  launch/    classpath, natives, process launch, log parsing
  loaders/   mod loaders (incl. ModLoader), Modrinth/CurseForge, content,
             modpacks (install & create), shaders
  lan/       LAN discovery
  server/    local servers
  app/       egui interface, 3D skin editor, characters (binary: mclaunch)
```

---

## 📜 Credits

- Created by **Karteek Vallabhaneni**.
- Header font: *Press Start 2P* (SIL Open Font License 1.1).
- Java builds: Eclipse Temurin by Adoptium.
- Content: Modrinth, CurseForge and their creators. Please support the mod authors you enjoy!
- Risugami's ModLoader by Risugami.

## ⚖️ License

This project is licensed under the
[Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International License (CC BY-NC-SA 4.0)](https://creativecommons.org/licenses/by-nc-sa/4.0/).
You may share and adapt it **with credit**, **not for commercial purposes**, and
**under the same license**. See [`LICENSE`](LICENSE) for details.

*This project was made with the help of AI.*

<p align="center">
  <a href="https://creativecommons.org/licenses/by-nc-sa/4.0/">
    <img src="https://licensebuttons.net/l/by-nc-sa/4.0/88x31.png" alt="CC BY-NC-SA 4.0">
  </a>
</p>
