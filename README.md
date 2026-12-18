# mclaunch

An offline-first Minecraft: Java Edition launcher written in Rust. One portable
executable, no sign-in, no telemetry. It plays every version from `rd-132211`
to the newest snapshot, installs mod loaders and shaders, and runs local
servers.

> **Offline mode is for people who own Minecraft: Java Edition.** mclaunch
> only downloads game files from Mojang's official servers (or uses your local
> copy) and never redistributes Mojang or OptiFine binaries.

## Quick start

1. Put `mclaunch.exe` (or `mclaunch` on Linux/macOS) in an empty folder. That
   folder holds everything; move it anywhere, e.g. a USB stick.
2. Java is installed for you: the first time a version needs it, mclaunch
   downloads the right Eclipse Temurin build (or use **Java → Install Java**).
   You can still drop your own archives into `java/` (see below).
3. Start it, pick a username (3–16 letters, digits or `_`), create an instance
   and press **PLAY** (or Enter).

The first download of a version needs the network once. After that, the
version list, game files, loaders and installers are cached, and the game
launches offline after a SHA-256 integrity check.

## Java: one-click Temurin, or drop zips into `java/`

**One click:** the **Java** tab has **Install Java (Eclipse Temurin)** buttons
for Java 8, 17, 21 and 25, plus a list of every version Adoptium offers. The
build matching this computer (Windows/macOS/Linux, x64/arm64) is fetched from
the Adoptium API, checked against its size and SHA-256, and saved as
`java/temurin-<major>-<arch>.zip` (`.tar.gz` on Linux/macOS). It is then
extracted and detected like any other archive. Clicking again updates to the
newest build of that version. On Windows on ARM and Apple Silicon, versions
without a native build (Java 8) use the x64 build through emulation.

**Automatic:** with **Install the Java a version needs automatically when I
press Play** (on by default), pressing Play on a version whose Java is missing
installs it first (Java 16 → Temurin 17). The Play screen also shows an
**Install Java N** button next to "Java N missing". Nothing is downloaded in
offline mode.

**Manual:** download JDK or JRE archives (for
example from [Adoptium](https://adoptium.net/temurin/releases/)) and drop them
into `java/`, e.g. `java/8.zip`, `java/17.zip`, `java/21.zip`, `java/25.zip`.
`.zip`, `.tar.gz` and `.tgz` all work, and the file names don't matter.

- Each archive is hashed (SHA-256) and extracted once into
  `java/.extracted/<hash>/`. Replacing an archive re-extracts it.
- The real version is detected by running `java -XshowSettings:properties
  -version`.
- The **Java** tab lists every runtime (archive, version, vendor, path,
  SHA-256). Press **Rescan** after adding archives, or just drop the archive
  onto the window.

Each Minecraft version declares the Java it needs (`javaVersion` in its JSON).
For JSONs without it, mclaunch falls back to: ≤1.16.5 → 8, 1.17 → 16,
1.18–1.20.4 → 17, 1.20.5+ → 21. Current releases (26.x) ask for Java 25. If
nothing matches (and automatic install is off or you are offline) you get a
message like *"Minecraft 1.21 needs Java 21 — install it from the Java tab
(one click) or drop a JDK 21 zip into java/"*. You can force a Java major version or a custom
`java` path per instance (**Edit → Java**). Java from `JAVA_HOME`/`PATH` can
also be used (Java tab checkbox).

## Folder layout

```
mclaunch.exe
config.toml            settings (theme, threads, offline mode, profiles, …)
java/                  your JDK archives; java/.extracted/ is launcher-managed
versions/<id>/         version JSONs and client jars
libraries/  assets/    shared game files
instances/<name>/      one game directory per instance
  saves/ mods/ resourcepacks/ shaderpacks/ config/ screenshots/
skins/ capes/          your skins (64×64 / 64×32) and capes (64×32) as PNGs
backups/worlds/        world backups: <instance>/<world>/<world>-<date>.zip
loaders/               cached loader installers, version lists, imported OptiFine / ModLoader
Cached-Downloads/      every downloaded mod, modpack, pack and plugin (see below)
servers/<name>/        local servers
integrity/<id>.sha256  SHA-256 manifest per installed version
logs/                  launcher logs and exported game logs
```

## Your data is never touched

Every delete, overwrite and move goes through one guard (`SafePath`). It
refuses to modify anything inside `saves/`, `mods/`, `world*/`,
`shaderpacks/`, `resourcepacks/`, `config/`, `screenshots/` (and `plugins/`)
of any instance or server. The launcher may only **add** new files there
(shader mods, imported packs), never replace existing ones. The two
exceptions are actions you take on the Mods tab: disabling a mod renames it
(`x.jar` → `x.jar.disabled`, never over another file), and removing or
updating one moves the old file to the recycle bin. Repair and
updates only rewrite game files. Deleting an instance or server requires
typing its name and moves the folder to the recycle bin. Deleting a world,
or restoring a backup over one, moves the old world folder to the recycle
bin too.

## Integrity: Verify and Repair

Downloads are checked against Mojang's SHA-1 and size. After an install,
mclaunch records a SHA-256 of every file in `integrity/<id>.sha256`.

- **Verify** re-hashes everything and reports OK / missing / corrupt.
- **Repair** re-downloads only the missing or corrupt files, then re-verifies
  with SHA-256.
- Both work on the whole **version family**, one version at a time: Verify or
  Repair on `26.3` also checks the loader versions built on it
  (`26.3-fabric…`, `26.3-forge…`), and on a loader version also checks the
  base version underneath.
- **Check & repair all** (Versions tab) goes through every installed version,
  base versions first, and repairs the ones that need it, one at a time.
- In **offline mode** (Settings) the network is never used. A version
  launches if its SHA-256 check passes.

## Worlds and backups

The **Worlds** tab (or 🌍 on an instance card) lists every world of an
instance: its icon, name, game mode, the Minecraft version it was saved
with, its size and when it was last played (read from `level.dat`).

- **Back up now** zips the world into `backups/worlds/<instance>/<world>/`.
- **Restore** a backup either replaces the world (the current one goes to
  the recycle bin first) or comes back as a new world next to it.
- **Copy to…** copies a world into another instance (under a free name).
- **Export…** saves the world as a zip anywhere; **Import world** adds a
  world from a zip (the world can be at the top or in a folder inside) or
  from a folder.
- **Automatic backups:** before each launch, every world that changed since
  its last backup is zipped (on by default). The newest *N* automatic
  backups per world are kept (5 by default); backups you make yourself are
  never deleted.

### Screenshots

The **📸 Screenshots** switch at the top of the Worlds tab shows the
instance's `screenshots/` folder as a gallery of thumbnails, newest first,
with the date each was taken. Click one for the full-size viewer: **◀ ▶**
(or the arrow keys) step through them, **📋 Copy** puts the picture on the
clipboard, **🖼 Open** opens it in your picture viewer and **🗑 Delete**
moves it to the recycle bin after asking. New screenshots appear by
themselves while you play.

## New instances: Guided or Advanced

**+ New instance** has two ways to set one up:

- **✨ Guided**, one question at a time:
  1. **Which Minecraft?** The newest release is picked for you. **Mods?**
     Vanilla, Fabric, Quilt, Forge or NeoForge (the recommended loader
     version for that Minecraft is used).
  2. **Start with a world?** No world, or a world made for you in one of the
     [game modes](#game-modes) (Survival, Creative, Hardcore, …, or a
     community mode such as OneBlock or Skyblock), with its name.
  3. **Name it**: name, icon, memory.
- **🛠 Advanced**: every setting on one page: version (snapshots, Beta and
  Alpha too), the mod loader **and its exact version**, the starting world
  (mode, name, seed, difficulty), Java, memory, window size, JVM and game
  arguments, shaders and notes.

The loader is installed and the world made in the background after the
instance is saved. Starting worlds are only for **new instances**: not for
modpacks, and not for instances that already exist (use the Worlds tab for
those).

## Game modes

Servers and new instances can start in a game mode:

| Mode | What it does | Minecraft |
|---|---|---|
| Survival, Creative | the normal game, or unlimited blocks and flying | any |
| Hardcore | survival on hard with one life | any |
| Peaceful | survival without hostile mobs | any |
| Superflat, Amplified, Large biomes | Minecraft's own world types | 1.1+ / 1.7.2+ / 1.3+ |
| Void | a 3×3 stone platform in an empty world | 1.20+ |

These set `server.properties` (game mode, difficulty, hardcore, `level-type`).
Void makes an empty (air) world and adds a small data pack,
`datapacks/mclaunch-void/`, that builds the platform once the spawn chunk is
loaded and keeps new players at the spawn point. It works from Minecraft 1.20
to the newest versions: `pack.mcmeta` has every format field, the functions
are in both the old and the new folder layout, and the spawn radius game rule
is written by its name in that version (`spawnRadius`, or `respawn_radius`
from 1.21.11).

### Community modes (experimental)

**OneBlock, Skyblock, AcidIsland, Lucky Block, Bingo, UHC, Parkour,
SkyWars, BedWars** (servers only), **Caves only** and **Ocean only** use the
most complete content the community publishes for them, found live when you
set up a server or a **new** instance (not modpacks or existing instances):

- **What kind of content** follows what you are making:
  - Paper, Purpur, Folia or Spigot servers: **plugins**. BentoBox add-ons
    (AOneBlock, BSkyBlock, AcidIsland, …) go in `plugins/BentoBox/addons/`
    and BentoBox comes with them.
  - Fabric, Forge or NeoForge servers and instances: **mods**, with their
    dependencies resolved like the Mods tab does (also the ones only the
    jar declares, such as Fabric API). When players need the mod too, the
    server setup says so and can make a matching client instance with it.
  - Vanilla servers and instances: **data packs**, put in the world's
    `datapacks/` before the world is first made.
- **Only exact matches:** a project is offered only if one of its versions
  declares exactly that Minecraft version and a matching loader. Each mode
  card says how many were found, or is greyed out with the reason.
- **Most complete first:** projects are ranked by the gameplay they describe
  (islands or worlds per player, phases or progression, quests or
  challenges, teams, updated in the last six months), then by downloads and
  the last update. The best match is preselected and shown with its author,
  downloads, last update, version, a link and why it was chosen; you can
  pick another result or search by name. Projects that only mention the
  mode, helpers for it ("… Advancements", "Recipes for …") and Hypixel
  SkyBlock tools are left out.
- **Sources:** Modrinth, and CurseForge too with an API key (Settings →
  Network).
- **Installed safely:** everything is downloaded from the official source
  when you create, checked (SHA-1 and SHA-512 from Modrinth, the file
  fingerprint from CurseForge), kept in `Cached-Downloads/`, and recorded
  in `mclaunch-community.json` (mods also in `mclaunch-mods.json`, so
  **Check for updates** knows them). Nothing is ever updated on its own.
  Plugins' own required dependencies (`depend:` in `plugin.yml`) and
  Modrinth's required dependencies come along.
- **All or nothing:** if you're offline, nothing compatible exists, or a
  download or a required dependency fails, nothing is created, and the
  setup window comes back with the reason.
- **New instances:** the world is still made by Minecraft's own server,
  with the mode's data pack or mods active: a Fabric, Forge or NeoForge
  server of the instance's loader for mods. (Quilt instances can't use
  community modes, as there is no Quilt server to make the world.)

Tested on real servers: Paper 1.21.4 with AOneBlock (BentoBox came along as
its dependency): a player joins, types `/ob` and gets an island; a vanilla
1.21.1 world made with the top-ranked Modrinth OneBlock data pack, which
Minecraft reports as enabled; and a Fabric 1.21.1 server with the top-ranked
Skyblock mod (and Fabric API, which only the jar declares), which starts
with it, plus a new-instance world made by a Fabric server with it. On
Modrinth, AOneBlock declares Minecraft 1.20.4 and 1.21.3+, but not 1.21.1, so
for a 1.21.1 Paper server another OneBlock plugin is picked.

## Instances: share, import and stats

- **☰ → Export / share…** on an instance card offers two formats:
  - **Full instance (.zip):** settings, mods, configs, resource and shader
    packs and, if you tick them, worlds and screenshots, with the size of
    each part shown. Logs and the launcher's own skin pack are left out,
    and the copy starts with no play history.
  - **Modrinth modpack (.mrpack):** opens the modpack creator with the
    instance's mods (Fabric, Quilt, Forge and NeoForge instances).
- **📥 Import…** (Instances tab) takes an exported instance zip or a modpack.
  An instance zip opens a small window with what is inside and the new
  name; the game and loader are downloaded right away so **Play** works
  straight after. Dropping such a zip on the window does the same.
- **Stats:** the Play screen shows time played, last played, launches,
  crashes and the longest session of the selected instance; the instance
  cards show launches and crashes too.

## Game options and resource packs

**⚙ Game options** (Play screen, or ☰ on an instance card) edits the
instance's `options.txt` without starting the game:

- **Video:** field of view, render and simulation distance, GUI scale, max
  framerate, brightness, fullscreen, VSync, entity shadows and view
  bobbing. Only the settings that version of Minecraft has are shown, and
  the FOV is stored the way that version expects (degrees from 1.19, a
  -1…1 value before).
- **Controls:** every key binding. Click one and press a key (Esc cancels),
  pick a mouse button from 🖱, or ✖ to unbind. Keys bound twice are
  highlighted. Both the old (LWJGL 2 key codes) and new (`key.keyboard.*`)
  formats are written correctly.
- **Resource packs:** the packs in `resourcepacks/` in two lists, *On* and
  *Off*. Drag (or ⬆ ⬇) to change the order; the top pack wins. **Turn on** /
  **Turn off** moves a pack between the lists. The launcher's own skin pack
  is kept. The Resource packs panel in Browse has a **Turn on & order…**
  button for the same window.

The game needs to have run once (so `options.txt` exists). Every other line
of the file is kept as it is, and editing is off while the instance runs.

## Mod loaders

The **Loaders** tab shows which loaders exist for a Minecraft version and
installs them into a new instance (or the selected one):

| Loader | How |
|---|---|
| Fabric, Quilt | meta API profile (`inheritsFrom` vanilla) |
| Forge 1.12.2+, NeoForge | official installer, run headless (`--installClient`) |
| Forge ≤ 1.12.1 | version JSON and universal jar from the installer |
| OptiFine | you import the jar (its licence forbids redistribution) |
| Risugami's ModLoader (Alpha 1.2.6 – Release 1.6.2) | you import the zip; mclaunch builds `<mc>-ModLoader` (see below) |

**Risugami's ModLoader** isn't on Modrinth or CurseForge, so you get the zip for
your Minecraft version yourself (archived copies exist, e.g. on
[MCArchive](https://mcarchive.net/mods/modloader)) and import or drop it on the
Loaders tab. Its Minecraft version is read from `ModLoader.class` (or the file
name) and matched to the name Mojang's version list uses: ModLoader 1.0.0 is
Minecraft `1.0`, "Beta 1.7.3" is `b1.7.3`. Installing
builds `versions/<mc>-ModLoader/`: the vanilla jar with ModLoader merged in and
`META-INF/` removed, pinned by SHA-1 so Verify/Repair keep it. The game starts
through a tiny launcher class (`mclaunch.LegacyLaunch`, source in
`crates/loaders/java/`) instead of LaunchWrapper, because ModLoader can't read
LaunchWrapper's `jar:` class locations. Mods go in the instance's `mods/` folder
(mods that replace Minecraft's own classes go in its **Jar mods** list, see
[Jar mods](#jar-mods-experimental)),
and Browse → Mods filters Modrinth by its `modloader` loader. The Minecraft
version list on the Loaders tab includes Beta and Alpha versions for this.

Installers and version lists are cached in `loaders/`, so reinstalling works
offline. Forge is funded by ads on its download page; please consider
[supporting it](https://www.patreon.com/LexManos/).

## Shaders

1. Make an instance with a loader: Fabric or Quilt (Iris + Sodium), NeoForge
   (Iris + Sodium, or Oculus + Embeddium), Forge (Oculus + Embeddium).
2. On the Play screen press **Enable shaders**. The matching mods for that
   exact Minecraft version come from Modrinth (cached), and the heap is raised
   to at least 4 GB with G1GC flags.
3. Drop shader pack `.zip` files onto the window, or use **+ Shader pack…**.
   They go into the instance's `shaderpacks/`.
4. In game: Options → Video Settings → Shader Packs (Iris: press `O`). The
   first pack is preselected only if the shader config doesn't exist yet.

For **vanilla**: download OptiFine for your version from optifine.net, then
use **Import OptiFine jar…** (or drop it on the window) and install it from
the Loaders tab. Shaders need OpenGL 3.2+. The Play screen shows your GPU and
OpenGL version and warns if it's too old.

## Mods

The **Mods** tab manages the mods of one instance (with Fabric, Quilt,
Forge or NeoForge). Pick the instance at the top.

- Searching is on **Browse → Mods** (the Mods tab's **Find mods** button
  opens it). It searches Modrinth, or CurseForge with an API key. **Install**
  picks the newest release for the instance's Minecraft version and loader
  and adds its required dependencies. Without a CurseForge key you can
  still install by **Project ID** (shown on the mod's CurseForge page);
  the website's dependency list is used.
- **Versions…** (on a search result, or next to a CurseForge Project ID)
  picks an exact version. Choose the Minecraft version first, then one of
  the loaders that version of the mod supports. The newest release for that
  combination is preselected, and older versions and betas are in the list.
  Dependencies are resolved for the same Minecraft version and loader. If
  the mod is already installed, the chosen version replaces it and the old
  jar goes to the recycle bin. You are warned when the choice doesn't match
  the instance. CurseForge lists the newest 500 files of a project.
- **Import from computer…** (or dropping `.jar` files on the Mods screen)
  adds jars after checking they contain mod metadata.
- **Installed** lists every jar with its name and version (read from the
  jar). The switch disables a mod by renaming it to `.jar.disabled` (instantly: only
  that file changes, and what was read from each jar is cached in
  `mclaunch-mods-scan.json`, so even big packs list quickly), and 🗑
  moves it to the recycle bin after asking. **Check for updates** looks up
  each jar on Modrinth by checksum. This works for jars from anywhere that
  are also published there. Updating puts the old file in the recycle bin.
  Nothing is ever updated on its own: mods only change when you click
  **Check for updates** and then **Update** (or **Update all**).
- What the launcher installed is recorded in
  `instances/<name>/mclaunch-mods.json`, along with source, project and
  version.

### Conflict and dependency checker

mclaunch reads what each jar declares (`fabric.mod.json`, `quilt.mod.json`,
`mods.toml`, `neoforge.mods.toml`, `mcmod.info`, including jars nested inside
jars) and looks for what would stop the game or crash it at start:

- the **same mod twice** (two jars with the same mod id),
- a mod for **another loader** (a Forge mod on Fabric; Fabric mods on Quilt
  are fine, Forge mods on NeoForge 1.20.1 are a warning). With **Sinytra
  Connector** enabled, Fabric/Quilt mods on Forge or NeoForge are fine (and
  Forgified Fabric API counts as Fabric API); with **Forgified Fabric API**
  installed, Fabric mods on Forge/NeoForge are fine too (Quilt-only mods
  are still reported); with **Kilt** or **Patchwork**, Forge mods on
  Fabric/Quilt are fine,
- **missing required mods** (all Fabric API modules are reported as one
  "Fabric API is missing"), and required mods that are **disabled**,
- mods that declare themselves **incompatible** with each other (Fabric/Quilt
  `breaks`, NeoForge `incompatible`), for the versions they name,
- mods made for **another Minecraft version** (Fabric/Quilt version
  predicates and Forge version ranges). Some jars declare a range that
  leaves out the version they are built for, so a mod also counts as
  fitting when the launcher installed it from Modrinth/CurseForge for this
  instance, or when its file name carries the version (`jei-1.21.1-…`,
  `…+mc1.21.1`).

The result is shown above the mod list and stays up to date by itself:
jars added, removed or renamed outside the launcher are picked up within
about a second and checked again (**🔍 Check mods** rescans on demand). And,
before a modded instance starts, problems pause the launch with a window
listing them. Every problem has buttons: **Disable**, **Enable**,
**Install … (Modrinth)** for a missing dependency, or **Search…** in Browse.
Nothing is changed unless you click one, and **Launch anyway** starts the
game as it is. The pre-launch check can be turned off in **Settings →
Defaults**. Vanilla, OptiFine and ModLoader instances are not checked.

### ModLoader dependency finder (experimental)

Old mods for **Risugami's ModLoader** don't say what else they need. On the
Mods tab of a ModLoader instance, **🔍 Scan mods** reads every `.jar` and
`.zip` in `mods/` and reports, per mod:

- **what it is**, looked up by checksum on Modrinth (and on CurseForge
  with an API key),
- **the classic libraries it needs**, found in its class files (classes it
  uses but doesn't contain), its sound folders and its readme:
  **ModLoaderMP**, **PlayerAPI**, **GuiAPI**, **AudioMod**, **ShockAhPI**
  and **old Forge**, plus **Not Enough Items** and **TooManyItems** as
  optional,
- whether each one **comes with the mod**, is **in another file** in
  `mods/`, is **in jar mods** (see below; a library bundled inside a jar mod
  such as the Aether counts too), or is **missing**, with links to get it
  (Modrinth for ModLoaderMP, [MCArchive](https://mcarchive.net) for all of
  them) and **Add to jar mods…** to add the download,
- **jar mods** found in `mods/` (they replace Minecraft's own classes and
  can't be loaded from there), with **Move to Jar mods**, and downloads
  whose classes sit in a folder inside the zip.

Mods for several loaders at once (with `fabric.mod.json` too, for example)
only get optional suggestions. Tested against real ModLoader mods from
Modrinth: The Aether, Equivalent Exchange, ComputerCraft, Block Helper,
Spawn Eggs, Mouse Tweaks, Agenta and others. ModLoader mods that come as
`.zip` files are listed, switched on and off, imported and dropped like jars.

### ModLoader mods: set up automatically

On the Mods tab of a ModLoader instance, **+ Import from computer…** (or
dropping files on the window) sets up each file where it works, the way the
mods' own install instructions say:

| The download | Goes to |
|---|---|
| a plain ModLoader mod (classes at the top of the zip) | `mods/` |
| a mod whose classes sit in a folder inside the zip (`ComputerCraft/`) | `mods/`, re-packed with that folder's contents |
| a jar mod (replaces Minecraft's own classes: ModLoaderMP, PlayerAPI, fixes, Better Than Wolves, the Aether, …) | **Jar mods**, from its `Jar/` or `MINECRAFT-JAR/` folder if it has one; source code and patches are left out |
| a zip around the real mod zip (`mods/EquivalentExchange.zip`) | each inner zip, set up the same way |
| a `resources/` folder (AudioMod sounds, textures) | the game's `resources/` folder |
| a config file at the top of the download (`BTWConfig.txt`) | the game folder, where the mod reads it |

New jar mods are put in order: libraries first (ModLoaderMP, PlayerAPI,
GuiAPI, ShockAhPI, AudioMod, old Forge), then small fixes, then big content
mods last, so they win when two change the same class. A report lists where
each file went. **⚙ Sort automatically** (Jar mods section) does the same
for what is already in `mods/`. Nothing is replaced: files are only added.

**Block ID clashes are fixed when the game starts.** Two old mods that want
the same block ID stop the game ("Slot 253 is already occupied by … when
adding …"). mclaunch sees that in the game's output, closes the game, finds
the config setting that holds the ID (in the game folder's `*.txt`, `*.cfg`
or `*.properties` files, or `config/`), moves it to a free ID (the old file
is kept as a `.bak`), remembers the ID as taken (`mclaunch-ids.json`) and
starts the game again, up to 8 times. If neither mod lets its ID be changed,
it says so: one of them has to be turned off.

Tested with real files: ModLoader 1.2.5 with ModLoaderMP, Better Than
Wolves, Grimoire of Gaia, Mine Little Pony, Stack 'Em, Colorful Spawning
Sheep, Font Fixer and three small fixes, from Modrinth. Everything was set
up automatically; Better Than Wolves and Grimoire of Gaia clashed on block
IDs 253, 254 and 255, which mclaunch moved in `BTWConfig.txt`; then the game
loaded every mod and made and opened a new world.

### Jar mods (experimental)

Many ModLoader-era mods and libraries (ModLoaderMP, PlayerAPI, GuiAPI,
AudioMod, ShockAhPI, the Aether, …) are **jar mods**: they replace classes
inside Minecraft's own jar, so they can't go in `mods/`. ModLoader instances
have a **Jar mods** section on the Mods tab for them, backed by the
instance's `jarmods/` folder:

- **Add jar mods…**, or drop zips and jars on the section. Drag rows (or use
  **⬆ ⬇**) to set the order; the switch turns one off (renamed to
  `.disabled`), and 🗑 moves it to the recycle bin. Like `mods/`, `jarmods/`
  is user data: the launcher only adds files there.
- **Order:** they are merged top to bottom, so when two change the same
  file, **the lower one wins**. Two jar mods that replace the same classes
  get a warning saying which one wins; so does one whose name or readme
  says it is for another Minecraft version ("for Minecraft Beta 1.7.3").
- **The game jar** is built when the list changes and checked again before
  each launch: the instance's `<mc>-ModLoader` jar (vanilla + ModLoader),
  then each jar mod that is on, in order, with `META-INF/` left out. A mod
  whose files sit in a folder inside its zip (`Aether_1.04/Jar/`,
  `MINECRAFT-JAR/`, `ComputerCraft/`) is merged from that folder; readmes
  and other files outside it are not. The result is a version of its own,
  `versions/<mc>-ModLoader-jarmods-<instance>/`, which inherits the
  ModLoader version and pins the jar's SHA-1, so Verify and Repair keep it.
  It is only rebuilt when something changed (the jar mods, their order or
  the ModLoader jar); the shared `<mc>-ModLoader` jar and other instances
  are never touched.
- If a jar mod can't be read, the message names the file and nothing is
  launched. With every jar mod off, the plain ModLoader version starts.
- A jar mod dropped or imported into `mods/` (or found there by the
  dependency finder) gets a one-click **Move to Jar mods**.

Tested with real files: ModLoaderMP 1.2.5 on Minecraft 1.2.5 with the real
ModLoader (the game starts and ModLoader loads ModLoaderMP from the merged
jar), and The Aether on Minecraft 1.0, merged from its `Jar/` folder with the
ModLoaderMP, PlayerAPI and ShockAhPI it bundles. The merged jars pass Verify.

## Modpacks

### Create a modpack

**Modpacks → Create a modpack** builds a pack file from mods you choose:

1. **Format:** Modrinth `.mrpack`, CurseForge `.zip` (`manifest.json`), or a
   plain zip of the game folder.
2. **Details:** name, version, author, summary, the Minecraft version and the
   loader. The newest loader version is filled in. **Start from an
   instance** copies an instance's version, loader and enabled mods, and lets
   you include its `config`, `resourcepacks`, `shaderpacks`, `kubejs`,
   `defaultconfigs` and `options.txt`.
3. **Mods:** add them from Modrinth or CurseForge (popular ones are listed
   first; CurseForge search needs an API key, or add by project ID). The
   right file for the pack's version and loader is picked, and required
   dependencies are added too. Remove any with 🗑.
4. **Create:** choose where to save it.

A `.mrpack` links Modrinth downloads (with SHA-1/SHA-512) and a CurseForge
pack links CurseForge files. Mods from the other site, and jars from your
computer, are put inside the pack (`overrides/mods/`). The creator shows
which mods that applies to; only share packs with mods you're allowed to
redistribute. A plain zip contains every jar and no metadata: unzip it into
a `.minecraft` folder. Packs made here install in mclaunch, the Modrinth App,
the CurseForge app, Prism and other launchers.

### Install a modpack

The **Modpacks** tab (or **Instances → Import modpack…**, or dropping the
file onto the window) installs a modpack into a **new** instance:

| Format | Detected by |
|---|---|
| Modrinth `.mrpack` | `modrinth.index.json` |
| CurseForge `.zip` | `manifest.json` (`minecraftModpack`) |
| MultiMC / Prism export | `mmc-pack.json` + `.minecraft/` |
| Any zip of a game folder | `mods/`, `config/`, … (optionally inside `.minecraft/` or one wrapper folder) |

- The Minecraft version and loader (Fabric, Quilt, Forge, NeoForge) come
  from the pack. For plain zips they are read from the bundled mods
  (`fabric.mod.json`, `quilt.mod.json`, `mods.toml`, `neoforge.mods.toml`,
  `mcmod.info`), and you can correct them before installing. Required mods
  that a plain zip is missing (e.g. Fabric API) are fetched from Modrinth.
- Files are downloaded 8 at a time, with retries and resume. Each one is
  checked against its size and SHA-1 (and SHA-512 for Modrinth). They are
  cached in `loaders/modpacks/`, so a reinstall works offline. **Cancel**
  stops the install and keeps what was downloaded.
- Overrides (configs, bundled mods, resource packs…) are copied first and
  `client-overrides` win over `overrides`. Paths that would escape the
  instance folder are skipped.
- `.mrpack` downloads are limited to the hosts the format allows
  (cdn.modrinth.com, github.com, raw.githubusercontent.com, gitlab.com).
- **CurseForge** works without an API key: the public website gives each
  file's name and size, and the download is size-checked. With a key
  (Settings → Network, from [console.curseforge.com](https://console.curseforge.com/)),
  files are SHA-1 checked and sorted by category. Mods whose authors block
  third-party downloads are listed instead of downloaded.
- Files that can't be downloaded are listed with a link to their page.
  Download them in your browser, then press **Look in Downloads** (or
  **Choose folder…**). The launcher adds the files whose names and checksums
  match. The list is also saved in the instance as `modpack.json`.
- The new instance gets at least 4 GB of memory (6 GB for packs with more
  than 150 mods). If anything fails, the half-built folder goes to the
  recycle bin; existing instances are never touched.

## Browse: resource packs, data packs, shader packs, modpacks, plugins

The **Browse** tab finds and installs mods (see Mods above) and content from **Modrinth** or
**CurseForge**, or adds files from your computer (**Import from computer…**).
Nothing comes from anywhere else.

| Kind | Installs into | Fits by |
|---|---|---|
| Resource packs | the instance's `resourcepacks/` (`texturepacks/` before 1.6) | Minecraft version |
| Data packs | `saves/<world>/datapacks/` of an instance world, or a server's world | Minecraft version, data pack files only |
| Shader packs | the instance's `shaderpacks/` | Minecraft version, Iris/OptiFine packs |
| Modpacks | a **new** instance (the Modpacks install flow) | — |
| Plugins | a Paper, Purpur, Folia or Spigot server's `plugins/` | Minecraft version and server software (Paper runs Spigot/Bukkit plugins; Folia only Folia ones) |

- With **Only show what fits** ticked, search results and the version that
  **Install** picks match the target. **Versions…** lists every version.
- Popular results show as soon as you open a kind: Modrinth always, and
  CurseForge too once a working API key is set (Settings → Network). Without
  a key, CurseForge installs work by **project ID** (shown on the project's
  CurseForge page).
- Installing shows a progress bar on the result (percent and MB downloaded).
- Files are checked (SHA-1 and size) and kept in `Cached-Downloads/`.
  Imported files are checked too (a resource pack needs `pack.mcmeta`, a
  data pack also `data/`, a shader pack `shaders/`, a plugin `plugin.yml`).
- The **Installed** list shows what is in the target folder. 🗑 moves a file
  to the recycle bin. Files are only ever added, never replaced.
- Shader packs need Iris/Oculus or OptiFine. On a modded instance without
  them, **Install shader support** adds Iris + Sodium (or Oculus + Embeddium)
  from Modrinth.

### Project details

Click a result's name (in any Browse tab) to open its page before
installing: icon, author, downloads, license, categories and links, with
**Install** and **Versions…** at the top, and four tabs:

- **Description:** the project's page text.
- **Gallery:** its screenshots; click one to see it big and step through them.
- **Changelog:** the newest releases with their date, channel (release,
  beta, alpha), loaders, Minecraft versions and changelog.
- **Dependencies:** what the newest version needs (required or optional).
  **Details ➡** opens a dependency's own page, and Back returns.

Modrinth works without anything else. CurseForge details need an API key
(Settings → Network); without one the page shows the summary and links to
the project.

## Cached-Downloads

Every mod, modpack, resource pack, data pack, shader pack and plugin the
launcher downloads (on its own or as part of a modpack) is kept, so the same
file is never downloaded twice. Installing it again, into another instance or
after removing it, copies the cached file (after checking its SHA-1/size).
Only a different version downloads again.

```
Cached-Downloads/
  mod/<minecraft>/<loader>/sodium-fabric-0.5.13+mc1.20.1.jar
  modpack/<minecraft>/<loader>/Fabulously.Optimized-5.2.8.mrpack
  plugin/<minecraft>/<paper|spigot|folia|…>/veinminer-paper-2.4.2.jar
  resourcepack/<minecraft>/…   datapack/<minecraft>/…   shaderpack/<minecraft>/…
```

You can delete the folder (or parts of it) any time to free space.

## Skins: 3D skin editor

The **Skins** tab is a 3D editor: you paint directly on the player model.

- **Rotate** by dragging empty space (or right/middle-drag), **zoom** with
  the scroll wheel, or jump to Front / Side / Back.
- **Tools:** pencil, eraser (overlay only, since the base layer is always
  solid in game), fill (same-coloured area of one face), colour picker (also
  Alt+click), darken and lighten. Brush sizes 1×1, 3×3, 5×5, and **Mirror
  left ↔ right** painting.
- **Layers:** paint "what I see", the base layer, or the overlay (hat,
  jacket, sleeves, pants). In overlay mode empty overlay pixels show as a
  faint shell so you can paint on them. Either layer and any body part can be
  hidden, and **Separate parts** pulls the limbs apart to reach the inner sides.
- **Colours:** colour picker with alpha (for the overlay), hex input, a
  palette and recent colours. Undo/redo (Ctrl+Z, Ctrl+Y), save with Ctrl+S.
- **Formats:** 64×64 with classic (4 px) or slim (3 px) arms, and legacy
  **64×32**. Legacy skins are shown as Minecraft shows them: left arm and leg
  mirror the right ones, only the head has an overlay, and a fully opaque hat
  layer is hidden. **Convert to 64×64** converts the way Minecraft does;
  converting to 64×32 asks first (the extra parts are lost).
- **Library:** skins are saved as standard PNGs in `skins/<name>.png` (the arm
  model is remembered in `skins/skins.json`). New skins start from a starter
  character, blank, or a copy of the current one. **Import…** (or dropping
  PNG files on the window) adds 64×64 / 64×32 skins, guessing slim arms;
  **Export…** saves a copy anywhere. Deleting (right-click a skin) moves it to
  the recycle bin.

### Poses

The **Pose** card next to the 3D view shows your skin (or cape) **standing,
walking, running, waving or sitting**, animated, with **⏸ Pause** to stop on
a frame. You can keep painting while it moves. Walking and running swing the
cape out behind you.

### Capes

The **🚩 Cape** switch at the top of the Skins tab turns the editor into a 3D
cape editor. The cape hangs on your player (the skin open in Skin mode, or
your Play skin) and you paint it with the same tools, brush sizes, mirror,
colours, undo/redo and Ctrl+S.

- **✨ Templates** has ten ready-made capes (Crimson, Ocean Waves, Creeper,
  Royal, Starry Night, Flame, Checkerboard, Rainbow, Ender, Emerald) and a
  blank one. They are drawn by the launcher's own code.
- Capes are standard 64×32 cape textures saved in `capes/<name>.png`.
  **Import…** (or dropping PNGs on the Skins screen in Cape mode) accepts
  64×32 capes and old 22×17 ones; **Export…** saves a copy anywhere; deleting
  moves a cape to the recycle bin.
- **Match edges & elytra to the design** colours the cape's edges, its inside
  and the elytra part of the texture from the outside design (templates
  already have them).
- **Wear as Cape / Elytra** (View) previews the texture as an elytra on the
  player's back. You can paint the elytra there too: it is the right half of
  the cape texture.
- **Wear on elytra in game:** offline Minecraft shows no capes, so mclaunch
  puts the chosen cape's design on the **elytra** (1.9 and newer) with the same
  resource pack as your skin. Only you see it.

### Characters

**🎭 Characters** (Skins tab) has 140 ready-made characters: 70 boys (classic
arms) and 70 girls (slim arms), each in Fantasy and Everyday styles. Filter
by Boys/Girls and style, and drag the preview to turn it. **Play as this
character** adds it to your skins and selects it on the Play screen. **Add to
my skins** opens it in the editor. The pack is
`crates/app/assets/characters/characters.zip`, laid out as
`Boys_Skins/<Style>/NN_Name.png` and `Girls_Skins/<Style>/NN_Name.png`.
Replace or extend it and rebuild to ship different characters.

**Skin packs:** **Import…** (or dropping a file on the Skins screen) also
accepts a **zip of skin PNGs**. Every 64×64 / 64×32 PNG inside is added,
named after its file.

### Playing with your skin

Pick who you join as on the Play screen's **Join as** card: the
**character** (one of your skins, or **🎭 Characters…** for the 140
ready-made ones) and the **cape** (worn on your elytra, see Capes), with a
3D preview of the character walking in it. **Play with this skin** in the
editor does the same. Offline accounts have no skin server, so the game gives the
player one of its default skins. Before launch, mclaunch adds a small
resource pack, `resourcepacks/mclaunch-skin-<hash>.zip`, that replaces the
default skins with yours, and switches it on in `options.txt` (on top of
your other packs):

- 1.19.3+: all 18 default skins; 1.8–1.19.2: Steve and Alex; 1.6–1.7.10:
  `steve.png` as 64×32; Alpha 1.2.2–1.5.2: a texture pack (`mob/char.png`).
- The pack format is read from the game jar, so the pack is never shown as
  incompatible.
- The game decides slim or classic arms from your username's UUID. mclaunch
  works that out and redraws the arms to match, so your skin always fits.
- **Only you see it** (F5, inventory). Other players see a default skin.
  Choosing **Game default** removes the pack from `options.txt`.

## Launcher updates

At startup mclaunch asks GitHub for the project's **Latest release** and
its list of published releases, and takes the newest of them, so updates
always go straight to the newest version (never one release at a time).
**Update now** checks once more before downloading. If that release is not
the version running (and not older than it), a window shows the release notes and asks: **Update now**, **Release
page**, **Skip this version** or **Not now**. **Nothing is downloaded or
replaced unless you click Update now.**

Update now downloads this computer's file from the release, checks its size
and SHA-256 (when GitHub lists one), and puts the new program in place of the
old one. The old program is kept next to it as `mclaunch.old` /
`mclaunch.old.exe` until the next update. **Restart now** starts the new
version (close the game first). **Settings → Launcher updates** has **Check
now**, turns the startup check off, and undoes a skipped version. If the
program's folder is not writable, download the new version from the
releases page instead. Offline mode never checks.

## LAN and servers

- **Open to LAN** works as in vanilla. The **LAN** tab lists games announced
  on your network (UDP multicast 224.0.2.60:4445) and joins them with the
  selected instance. Manual `host:port` join is there too.
- The **Servers** tab creates local servers (Vanilla, Paper, Purpur, Folia,
  Spigot via BuildTools, Fabric, Forge, NeoForge). **+ New server** has two
  ways to set one up:
  - **✨ Guided**, in four steps: the server software (each explained;
    Paper is recommended) and Minecraft version, a
    [game mode](#game-modes) (Hardcore, Superflat, …, or a community mode
    such as OneBlock or Skyblock),
    who plays (player count, PvP, whitelist, difficulty, the message in the
    server list), then the name, memory and the EULA. **Start the server
    when it's installed** starts it right after.
  - **🛠 Advanced**: every setting on one page: software and loader
    version, memory, extra Java arguments, port and address, game mode,
    world folder, seed, world type and generator settings, structures,
    Nether, spawn protection, world border, player game mode, difficulty,
    hardcore, PvP, flight, command blocks, monsters, view and simulation
    distance, max players, whitelist, online mode, MOTD, operator level and
    idle kick.

  Each server has Start/Stop, a RAM setting and five tabs. You accept the
  EULA yourself with a checkbox.
  - **Console:** the live log, a command line and quick buttons (who's on,
    day, clear weather, save world).
  - **Players:** who is online (from the log and the `list` command) with
    **Op/Deop**, **Kick** and a menu for ban, game mode and teleport to
    spawn; the **whitelist** (turn on/off, add, remove); operators and
    banned players. Changes are sent as server commands, so the server must
    be running.
  - **Icon & MOTD:** a live preview of how the server looks in the game's
    Multiplayer list. The icon comes from any picture (cropped and scaled to
    64×64) or from one of your skins' faces. The MOTD editor inserts colour
    and style codes at the cursor and counts the characters per line.
  - **server.properties:** a form for the common settings.
  - **📈 Performance:** TPS, memory and players over the last 30 minutes,
    as small graphs with the current value on top (hover a graph for exact
    numbers). Memory is read from the server's process; TPS comes from the
    server's own command (`tps` on Paper, Purpur, Folia and Spigot, `forge
    tps` / `neoforge tps`, `tick query` on Vanilla and Fabric 1.20.3+), run
    quietly every 15 seconds without showing in the console.
- Servers that are running when you close mclaunch are stopped cleanly
  (the world is saved) before it exits.
- Local servers default to `online-mode=false` so offline profiles can join.
  **That means anyone can join with any name: only use it for LAN or private
  play** (and a whitelist if the port is reachable from the internet).
- Quick-join: pick a saved server or LAN game on the Play screen. mclaunch
  uses `--quickPlayMultiplayer` on 1.20+ and `--server/--port` on older
  versions.

## Settings: storage and backup

**Settings → Storage** shows what takes space: a bar for the whole folder,
then each part (worlds, world backups, mods and packs, Cached-Downloads,
game versions, libraries and assets, Java, servers, launcher cache, logs)
with its size. Click a part to see what is inside. **Clean up…** only offers
what is safe to remove: the download cache, game versions no instance or
server uses, unpacked Java runtimes, the launcher cache, logs older than a
week, and automatic world backups beyond the newest one. Each asks first
and says how much it frees. Worlds, mods and other user data are never
cleaned there.

**Settings → Backup & restore** exports one small zip with the launcher
settings (the CurseForge key only if you tick it), skins, capes and every
instance's settings (`instance.toml`, `options.txt`, `servers.dat`), to move
to another computer or keep safe. Importing it lets you choose the parts.
Skins and capes are added next to yours (identical ones are skipped, nothing
is replaced). Missing instances are created and download their game files
when you press Play.

## Keyboard

- **Enter**: play the selected instance (Play screen)
- **Ctrl+F**: search versions

## Building

Requires Rust 1.87+ (stable).

```bash
cargo build --release -p mclaunch
```

The binary is `target/release/mclaunch(.exe)`, fully self-contained (the
fonts and icon are embedded). On Windows the release build is a GUI app
with no console window. Linux needs the usual X11/Wayland and OpenGL
libraries at runtime.

`scripts/package.sh` builds release binaries into `dist/`. On Linux/macOS it
also cross-compiles `dist/mclaunch.exe` for Windows when
[`zig`](https://ziglang.org/download/) and `cargo-zigbuild` are installed.

### GitHub Actions

`.github/workflows/build.yml` builds Windows x64, Linux x64 and macOS (Apple
Silicon and Intel) on every push to `main`, then publishes a GitHub release.
The tag and title come from `version` in `Cargo.toml`: `1.1.3` gives tag
`v1.1.3` and title **mclaunch v1.1.3**. To release a new version, bump the
version in `Cargo.toml` and push. Pushing again with the same version updates
that release's files. Pull requests only build and test.

The macOS builds are not signed. On first start macOS will block them:
right-click → **Open**, or run `xattr -d com.apple.quarantine mclaunch`.

### Tests

```bash
cargo clippy --all-targets -- -D warnings
cargo test
```

Integration tests that need the network and Java are `#[ignore]`d. Run them
with a scratch launcher root that has Java archives in `java/`:

```bash
MCLAUNCH_IT_ROOT=/path/to/root cargo test -p mclaunch-launch --test launch_matrix -- --ignored --test-threads=1
MCLAUNCH_IT_ROOT=/path/to/root cargo test -p mclaunch-launch --test loader_matrix -- --ignored --test-threads=1
MCLAUNCH_IT_ROOT=/path/to/root cargo test -p mclaunch-server --test server_it -- --ignored --test-threads=1
cargo test -p mclaunch-loaders --test shaders_it -- --ignored
MCLAUNCH_IT_ROOT=/path/to/root cargo test -p mclaunch-loaders --test modpack_it -- --ignored --test-threads=1
cargo test -p mclaunch-loaders --test mods_it -- --ignored --test-threads=1
MCLAUNCH_IT_MC=1.21.1 cargo test -p mclaunch-loaders --test mods_it -- --ignored checker_accepts_popular_mods   # no false mod-checker reports
cargo test -p mclaunch-download -- --ignored
cargo test -p mclaunch -- --ignored temurin   # downloads real Temurin builds
cargo test -p mclaunch-loaders -- --ignored live_search_each_kind   # Browse: search + install each kind
cargo test -p mclaunch-loaders --lib -- --ignored live_modrinth_details   # Browse: project details
MCLAUNCH_IT_ROOT=/path/to/root cargo test -p mclaunch -- --ignored apply_with_real_jars   # skin pack vs real jars
cargo test -p mclaunch-loaders --test mldeps_it -- --ignored   # ModLoader dependency finder on real mods (The Aether, …)
(cd crates/server/tests/bot && npm install)   # the test player for the AOneBlock test (Node.js)
MCLAUNCH_IT_JAVA25=/path/to/java25 MCLAUNCH_IT_BOT=crates/server/tests/bot cargo test -p mclaunch-server --test gamemodes_it -- --ignored --nocapture --test-threads=1   # game modes on real servers (Void; AOneBlock on Paper with a test player; OneBlock data pack; Skyblock mod on Fabric)
cargo test -p mclaunch-loaders --test community_it -- --ignored --nocapture   # community modes: what is found and ranked for each target
MCLAUNCH_IT_MODS=/folder/of/modloader-mods MCLAUNCH_IT_INSTANCE=/root/instances/Name cargo test -p mclaunch-loaders --test mlsetup_it -- --ignored --nocapture   # ModLoader auto-setup on real files
cargo test -p mclaunch -- --ignored --nocapture live_new_instance_world   # a new instance with a Void world
MCLAUNCH_IT_MODLOADER_DIR=/path/with/ModLoader-zips cargo test -p mclaunch-loaders --test jarmods_it -- --ignored --nocapture   # jar mods merged on real Minecraft, then Verify
cargo test -p mclaunch -- --ignored --nocapture live_server_performance   # real Paper server: TPS, memory, players
MCLAUNCH_IT_ROOT=/path/to/root MCLAUNCH_IT_MODLOADER="/path/ModLoader 1.5.2.zip" cargo test -p mclaunch-loaders -- --ignored live_install_real_modloader
```

- The launch matrix covers rd-132211, a1.2.6, b1.7.3, 1.5.2, 1.8.9, 1.12.2,
  1.16.5, 1.20.1, the latest release and the latest snapshot.
- The loader matrix covers Fabric, Quilt, Forge (1.20.1, 1.12.2, legacy
  1.7.10) and NeoForge.
- Add `MCLAUNCH_IT_LAUNCH=1` to actually start each game (a window opens for
  about 20 seconds).

### Environment variables

| Variable | Effect |
|---|---|
| `MCLAUNCH_HOME` | Use this folder instead of the executable's folder |
| `MCLAUNCH_LOG` | Log filter, e.g. `debug` or `mclaunch_launch=trace` |
| `MCLAUNCH_SCREEN` | Start on a tab (`play`, `worlds`, `mods`, `modpacks`, `browse`, `versions`, `servers`, `skins`, `java`, …) |
| `MCLAUNCH_SCREENSHOT` | Save a PNG of the window after a few seconds, then exit |
| `MCLAUNCH_CHARACTERS` | Open the Characters gallery at startup (screenshots) |
| `MCLAUNCH_CREATE_PACK` | Open Modpacks → Create at startup (screenshots) |
| `MCLAUNCH_AUTOPLAY` | Launch the selected instance at startup (testing) |
| `MCLAUNCH_SKIN_MODE` | `cape`: open the Skins tab in Cape mode (screenshots) |
| `MCLAUNCH_CAPE_TEMPLATES` | Open the cape templates at startup (screenshots) |
| `MCLAUNCH_UPDATE_URL` | Use this releases API instead of GitHub (`<url>/latest` and `<url>?per_page=30`; testing) |
| `MCLAUNCH_ELYTRA` | Start the cape editor on the elytra preview (screenshots) |
| `MCLAUNCH_DETAILS` | `<modrinth id>[:gallery\|changelog\|deps]`: open a project page in Browse (screenshots) |
| `MCLAUNCH_SERVER_TAB` | `players`, `appearance`, `properties` or `performance`: open that server tab (screenshots) |
| `MCLAUNCH_SETTINGS_TAB` | `storage` or `backup`: open that Settings tab (screenshots) |
| `MCLAUNCH_WORLDS_TAB` | `screenshots`: open the screenshot gallery on the Worlds tab (screenshots) |
| `MCLAUNCH_GAME_OPTIONS` | `video`, `controls` or `packs`: open Game options for the selected instance (screenshots) |
| `MCLAUNCH_POSE` | `walk`, `run`, `wave` or `sit`: start the skin editor in that pose (screenshots) |
| `MCLAUNCH_START_SERVER` | Name of a server to install (if needed) and start at startup (testing) |
| `MCLAUNCH_NEW_SERVER` | `guided` or `advanced`: open New server (with `MCLAUNCH_NEW_SERVER_STEP`, `MCLAUNCH_NEW_SERVER_MODE`, `MCLAUNCH_NEW_SERVER_MC`; screenshots) |
| `MCLAUNCH_NEW_INSTANCE` | `guided` or `advanced`: open New instance (with `MCLAUNCH_NEW_INSTANCE_STEP`, `MCLAUNCH_NEW_INSTANCE_MODE`; screenshots) |
| `MCLAUNCH_MLDEPS_SCAN` | `1`: run the ModLoader dependency finder when the Mods tab opens (screenshots) |

## Architecture

```
crates/
  core/      paths, config, manifest + version JSON models, rules, args, instances
  safety/    SafePath guard
  download/  HTTP, parallel downloader, SHA-1/SHA-256 integrity, install/verify/repair
  java/      java/ archive scan, extraction, detection, version mapping
  launch/    classpath, natives, legacy fixes, process spawn, log parsing
  loaders/   Fabric/Quilt/Forge/NeoForge/OptiFine/ModLoader, Modrinth, modpacks, mod checker, project details, server sources, shaders
  lan/       LAN discovery
  server/    local servers
  app/       egui front-end, skin/cape editor, worlds and backups, storage, self-update (binary: mclaunch)
```

Long tasks run on tokio. The UI receives progress and results over a
`tokio::sync::mpsc` channel and never blocks.

## Notes and limitations

- Old LWJGL 2 versions on Linux need the `xrandr` program. mclaunch provides
  a small stand-in if it's missing.
- The OptiFine patch step uses OptiFine's own `optifine.Patcher` and falls
  back to the plain jar. It has not been tested against every OptiFine
  release.
- Spigot's BuildTools needs `git` on Linux/macOS (it downloads a portable
  git on Windows).
- In-game skins are local only (see "Playing with your skin"). Capes only
  show in game as your elytra's design; a real cape needs an online account.
- The mod checker only knows what jars declare. A crash caused by code that
  two mods both change is not something it can predict.
- The ModLoader dependency finder and jar mods are experimental: the
  finder can miss a library or suggest one a mod doesn't really need, and
  not every pair of jar mods was made to work together (the warnings say
  when two replace the same classes).
- The UI is English only for now.
- The header font is *Press Start 2P* (SIL Open Font License 1.1, see
  `crates/app/assets/fonts/OFL.txt`).
