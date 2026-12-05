# mclaunch

**An offline-first Minecraft: Java Edition launcher written in Rust.**
One portable executable, no sign-in, no telemetry, and a clean, themeable interface.

Author: **Karteek Vallabhaneni**

![version](https://img.shields.io/badge/version-1.1.2-5DBB63) ![rust](https://img.shields.io/badge/rust-1.87%2B-orange) ![platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-lightgrey)

> **Offline mode is for people who own Minecraft: Java Edition.** mclaunch only
> downloads game files from Mojang's official servers and never redistributes
> Mojang or OptiFine binaries.

---

## ✨ What it can do

### 🎮 Play any version
- Plays everything from `rd-132211` to the newest snapshot.
- Instances: each has its own game folder, memory, Java and arguments.
- Files are checked with SHA-256 before launch: **Verify** finds broken files and **Repair** re-downloads only those.
- After the first download, the game launches fully offline.
- Quick-join a server or a LAN game straight from the Play screen.

### ☕ One-click Java (Eclipse Temurin)
- Installs the right Java for your computer (Windows / macOS / Linux, x64 / ARM) from Adoptium with one click.
- **Automatic mode:** press Play and the Java that version needs (8, 17, 21 or 25) is downloaded and set up for you.
- Every download is SHA-256 checked. You can also drop your own JDK archives into `java/`.

### 🔎 Browse and install content
All from **Modrinth** or **CurseForge**, or imported from your computer:

| Content | Where it goes |
|---|---|
| Mods | the instance's `mods/` (required dependencies are installed too) |
| Resource packs | `resourcepacks/` (`texturepacks/` before 1.6) |
| Data packs | the `datapacks/` folder of a world, in an instance or on a server |
| Shader packs | `shaderpacks/` (installs Iris/Oculus support in one click) |
| Modpacks | a new instance (`.mrpack`, CurseForge, MultiMC/Prism, plain zips) |
| Plugins | the `plugins/` folder of a Paper, Purpur, Folia or Spigot server |

- Popular Modrinth results show before you search, and **Versions…** lets you pick an exact version.
- Results are filtered to your instance's Minecraft version and loader.
- Mod tools: turn mods on or off, check for updates, and keep a **global mod list** that is added to every compatible instance.

### 👤 3D skin editor
- Paint directly on a rotating 3D player model (no flat texture editing).
- Pencil, eraser, fill, colour picker, darken/lighten, mirror painting, brush sizes, and undo/redo.
- Works on both layers (base and overlay). You can hide body parts or pull them apart to reach hidden sides.
- Supports **64×64** (classic and slim arms) and **legacy 64×32**, converting between them the way Minecraft does.
- **Play with your skin:** choose a skin on the Play screen, and mclaunch applies it in game with a resource pack. The arms are adjusted automatically to the model the game uses.

### 🔧 Mod loaders and shaders
- Fabric, Quilt, Forge (including legacy versions), NeoForge, and OptiFine (you import the jar yourself).
- **Enable shaders** installs Iris + Sodium or Oculus + Embeddium for the exact version, and checks that your GPU and OpenGL can run them.

### 🖥 Servers and LAN
- Create local servers: Vanilla, Paper, Purpur, Folia, Spigot, Fabric, Forge and NeoForge.
- Each server has a live console, a `server.properties` editor, and a RAM setting.
- LAN games on your network are found automatically.

### 🛡 Your data is safe
- Every write goes through one safety guard: worlds, mods, configs, screenshots and packs are never overwritten.
- Removing something moves it to the **recycle bin**.
- Deleting an instance or server requires typing its name.

---

## 🚫 What it can't do (known issues)

- **macOS: older Minecraft versions don't work properly or don't launch at all.** Newer versions run, but old releases (especially those using LWJGL 2) are unreliable on macOS.
- macOS builds are **not signed**: right-click → **Open** the first time, or run `xattr -d com.apple.quarantine mclaunch`.
- **Your custom skin is only visible to you.** Offline accounts have no skin server, so other players see a default skin.
- **CurseForge search needs a free API key** (Settings → Network). Without one, you can only install by project ID.
- Some CurseForge authors block downloads from third-party apps. Those files must be downloaded in a browser and imported.
- No Microsoft account login: offline profiles only.
- OptiFine must be downloaded by you (its licence forbids redistribution), and its patching hasn't been tested on every release.
- Spigot's BuildTools needs `git` on Linux/macOS.
- The interface is English only for now.

---

## 🚀 Quick start

1. Put `mclaunch.exe` (or `mclaunch` on Linux/macOS) in an empty folder. That folder holds everything, so it works from a USB stick too.
2. Start it, pick a username (3–16 letters, digits or `_`), and create an instance.
3. Press **PLAY** (or Enter). Java is installed automatically if it's missing.

---

## 📁 Folder layout

```
mclaunch.exe
config.toml          settings
java/                Java runtimes (Temurin installs land here)
versions/ libraries/ assets/   shared game files
instances/<name>/    one game folder per instance
skins/               your skins (standard PNGs)
servers/<name>/      local servers
loaders/             cached installers, mods, packs and modpacks
logs/                launcher and game logs
```

---

## 🛠 Building from source

Requires Rust 1.87+.

```bash
cargo build --release -p mclaunch
```

The binary is in `target/release/`. Run the tests with:

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```

GitHub Actions builds Windows, Linux and macOS on every push. Pushing a tag publishes a release.

---

## 🧱 Architecture

```
crates/
  core/      paths, config, version models, arguments, instances
  safety/    the SafePath guard that protects user data
  download/  downloader, SHA-1/SHA-256 integrity, Temurin installer
  java/      Java discovery, extraction and version matching
  launch/    classpath, natives, process launch, log parsing
  loaders/   mod loaders, Modrinth/CurseForge, content, modpacks, shaders
  lan/       LAN discovery
  server/    local servers
  app/       egui interface, 3D skin editor (binary: mclaunch)
```

---

## 📜 Credits

- Created by **Karteek Vallabhaneni**.
- Header font: *Press Start 2P* (SIL Open Font License 1.1).
- Java builds: Eclipse Temurin by Adoptium.
- Content: Modrinth and CurseForge and their creators. Please support the mod authors you enjoy!

*This project was made with the help of AI.*

[![License: CC BY-NC-SA 4.0](https://img.shields.io/badge/License-CC%20BY--NC--SA%204.0-blue.svg)](https://creativecommons.org/licenses/by-nc-sa/4.0/)
