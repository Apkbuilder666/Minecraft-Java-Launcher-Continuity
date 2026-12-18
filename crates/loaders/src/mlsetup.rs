//! ModLoader auto-setup: given the files a ModLoader game needs (mods,
//! libraries, jar mods), put each where it works, the way the mods' own
//! install instructions say:
//!
//! * plain ModLoader mods (classes at the top of the zip) → `mods/`;
//! * mods whose classes sit in a folder inside the zip (`ComputerCraft/`)
//!   → re-packed with that folder's contents into `mods/`;
//! * jar mods (they replace Minecraft's own classes: ModLoaderMP, PlayerAPI,
//!   fixes, Better Than Wolves, the Aether, …) → the instance's Jar mods,
//!   merged into the game jar at launch, ordered libraries first, then
//!   small fixes, then big content mods (the last one wins a conflict);
//! * zips inside a zip (`mods/EquivalentExchange.zip`) → each set up the
//!   same way;
//! * `resources/` folders (sounds for the AudioMod, textures) → the game's
//!   `resources/` folder.
//!
//! Files are only ever added (nothing in `mods/`, `jarmods/` or `resources/`
//! is replaced).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use mclaunch_safety::{SafePath, SafetyError};

use crate::jarmods;
use crate::mldeps::{self, LIBRARIES};

/// Where one file went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// `mods/<name>` as it is.
    Mods(String),
    /// `mods/<name>`, re-packed from the folder inside the zip.
    Repacked { name: String, folder: String },
    /// The Jar mods list. `library`: a library others need (merged first).
    JarMod { name: String, library: bool, folder: Option<String> },
    /// Files copied into the game's `resources/` folder.
    Resources(usize),
    /// A config file the mod reads from the game folder (`BTWConfig.txt`).
    Config(String),
    /// Already there (same name): left as it is.
    AlreadyThere(String),
}

impl Placed {
    pub fn describe(&self) -> String {
        match self {
            Placed::Mods(n) => format!("{n} → mods/"),
            Placed::Repacked { name, folder } => format!("{name} → mods/ (from the \"{folder}\" folder inside it)"),
            Placed::JarMod { name, library: true, .. } => format!("{name} → Jar mods (a library: merged first)"),
            Placed::JarMod { name, folder: Some(f), .. } => format!("{name} → Jar mods (from \"{f}\")"),
            Placed::JarMod { name, .. } => format!("{name} → Jar mods"),
            Placed::Resources(n) => format!("{n} sound/texture file(s) → resources/"),
            Placed::Config(n) => format!("{n} → the game folder (its settings and block IDs)"),
            Placed::AlreadyThere(n) => format!("{n} is already set up"),
        }
    }
}

/// What happened to each file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// `(file, where its parts went)`.
    pub done: Vec<(String, Vec<Placed>)>,
    /// `(file, why it wasn't set up)`.
    pub errors: Vec<(String, String)>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut lines: Vec<String> = Vec::new();
        for (f, placed) in &self.done {
            let parts: Vec<String> = placed.iter().map(Placed::describe).collect();
            lines.push(format!("{f}: {}", parts.join("; ")));
        }
        for (f, e) in &self.errors {
            lines.push(format!("{f}: {e}"));
        }
        lines.join("\n")
    }
}

/// Is this archive a library (most of its own, readable classes belong to
/// ModLoaderMP, PlayerAPI, GuiAPI, ShockAhPI, AudioMod or old Forge)?
pub fn is_library(c: &mldeps::Contents) -> bool {
    let named: Vec<&String> = c.defined.iter().filter(|d| d.contains('/') || d.len() > 3).collect();
    if named.is_empty() {
        return false;
    }
    let owned = named
        .iter()
        .filter(|d| {
            let top = d.split('$').next().unwrap_or(d);
            LIBRARIES.iter().any(|l| l.classes.contains(&top) || l.packages.iter().any(|p| d.starts_with(p)))
        })
        .count();
    owned * 2 >= named.len()
}

/// A `resources/` folder in the archive (at the top or one folder down):
/// its prefix (`resources/`, `Aether_1.04/Resources/`).
fn resources_prefix(names: &[String]) -> Option<String> {
    names.iter().find_map(|n| {
        let parts: Vec<&str> = n.split('/').collect();
        (0..parts.len().saturating_sub(1).min(2)).find_map(|i| {
            parts[i].eq_ignore_ascii_case("resources").then(|| format!("{}/", parts[..=i].join("/")))
        })
    })
}

/// Set up `files` (zips or jars from the computer) for the ModLoader
/// instance in `instance_dir`.
pub fn setup(safe: &SafePath, instance_dir: &Path, files: &[PathBuf]) -> Report {
    let mut report = Report::default();
    let mut new_jarmods: Vec<(String, bool, u64)> = Vec::new();
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read(f) {
            Ok(bytes) => match place(safe, instance_dir, &name, &bytes, &mut new_jarmods, 0) {
                Ok(placed) => report.done.push((name, placed)),
                Err(e) => report.errors.push((name, e)),
            },
            Err(e) => report.errors.push((name, e.to_string())),
        }
    }
    if !new_jarmods.is_empty() {
        if let Err(e) = reorder(safe, instance_dir, &new_jarmods) {
            report.errors.push(("Jar mods order".into(), e.to_string()));
        }
    }
    report
}

fn place(
    safe: &SafePath,
    inst: &Path,
    name: &str,
    bytes: &[u8],
    new_jarmods: &mut Vec<(String, bool, u64)>,
    depth: u32,
) -> std::result::Result<Vec<Placed>, String> {
    let lower = name.to_ascii_lowercase();
    if !(lower.ends_with(".zip") || lower.ends_with(".jar")) {
        return Err("not a .zip or .jar".into());
    }
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "not a readable zip or jar".to_string())?;
    let names: Vec<String> = z.file_names().map(str::to_string).collect();
    let mut placed = Vec::new();

    // sounds and textures for the game's resources/ folder
    if let Some(prefix) = resources_prefix(&names) {
        let mut n = 0;
        for entry in names.iter().filter(|e| e.starts_with(&prefix) && !e.ends_with('/')) {
            let rel = &entry[prefix.len()..];
            if rel.split('/').any(|p| p == ".." || p.is_empty()) {
                continue;
            }
            let mut buf = Vec::new();
            if let Ok(mut e) = z.by_name(entry) {
                if e.read_to_end(&mut buf).is_err() {
                    continue;
                }
            }
            match safe.create_new(&inst.join("resources").join(rel), &buf) {
                Ok(()) => n += 1,
                Err(SafetyError::AlreadyExists(_)) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        if n > 0 {
            placed.push(Placed::Resources(n));
        }
    }

    // config files the mod reads from the game folder (its readme says to
    // copy them to .minecraft): only at the top of the download
    for entry in names.iter().filter(|e| !e.contains('/')) {
        let l = entry.to_ascii_lowercase();
        let config = l.contains("config") && [".txt", ".cfg", ".properties"].iter().any(|x| l.ends_with(x));
        if !config {
            continue;
        }
        let mut buf = Vec::new();
        if let Ok(mut e) = z.by_name(entry) {
            if e.read_to_end(&mut buf).is_err() {
                continue;
            }
        }
        match safe.create_new(&inst.join(entry), &buf) {
            Ok(()) => placed.push(Placed::Config(entry.clone())),
            Err(SafetyError::AlreadyExists(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
    }

    let classes: Vec<&String> = names.iter().filter(|n| n.ends_with(".class")).collect();
    let nested: Vec<String> = names
        .iter()
        .filter(|n| {
            let l = n.to_ascii_lowercase();
            (l.ends_with(".zip") || l.ends_with(".jar")) && !n.ends_with('/')
        })
        .cloned()
        .collect();
    // a download that is only a wrapper for the real mod zip(s)
    if classes.is_empty() && !nested.is_empty() && depth < 2 {
        for n in nested {
            let mut buf = Vec::new();
            z.by_name(&n).map_err(|e| e.to_string())?.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            let inner_name = n.rsplit('/').next().unwrap_or(&n).to_string();
            placed.extend(place(safe, inst, &inner_name, &buf, new_jarmods, depth + 1)?);
        }
        return Ok(placed);
    }
    if classes.is_empty() {
        return if placed.is_empty() { Err("has no class files: not a ModLoader mod".into()) } else { Ok(placed) };
    }

    let contents = mldeps::read_archive(bytes).ok_or("not a readable zip or jar")?;
    let (root, named) = jarmods::jar_root(&names);
    let tmp = tempfile_for(inst, name)?;
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    let result = (|| {
        if contents.jar_mod {
            // the Jar mods list (merged into the game jar from its folder)
            match jarmods::add_file(safe, inst, &tmp, name) {
                Ok(()) => {
                    let library = is_library(&contents);
                    new_jarmods.push((name.to_string(), library, bytes.len() as u64));
                    placed.push(Placed::JarMod {
                        name: name.to_string(),
                        library,
                        folder: (named || !root.is_empty()).then(|| root.clone()),
                    });
                }
                Err(e) if e.contains("already") => placed.push(Placed::AlreadyThere(name.to_string())),
                Err(e) => return Err(e),
            }
        } else if root.is_empty() {
            match safe.copy_new(&tmp, &inst.join("mods").join(name)) {
                Ok(_) => placed.push(Placed::Mods(name.to_string())),
                Err(SafetyError::AlreadyExists(_)) => placed.push(Placed::AlreadyThere(name.to_string())),
                Err(e) => return Err(e.to_string()),
            }
        } else {
            // ModLoader reads classes at the top of the zip only
            let repacked = repack(bytes, &root)?;
            match safe.create_new(&inst.join("mods").join(name), &repacked) {
                Ok(()) => placed.push(Placed::Repacked { name: name.to_string(), folder: root.clone() }),
                Err(SafetyError::AlreadyExists(_)) => placed.push(Placed::AlreadyThere(name.to_string())),
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_file(&tmp);
    result.map(|()| placed)
}

fn tempfile_for(inst: &Path, name: &str) -> std::result::Result<PathBuf, String> {
    let dir = inst.join(".mclaunch-setup");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(name))
}

/// A zip of the entries under `root`, moved to the top (no `META-INF/`,
/// sources or patches).
fn repack(bytes: &[u8], root: &str) -> std::result::Result<Vec<u8>, String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    {
        let mut w = zip::ZipWriter::new(&mut out);
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for i in 0..z.len() {
            let mut e = z.by_index(i).map_err(|e| e.to_string())?;
            let Some(rel) = e.name().strip_prefix(root).map(str::to_string) else { continue };
            if jarmods::skip_entry(&rel) {
                continue;
            }
            let mut buf = Vec::new();
            e.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            w.start_file(rel.as_str(), opts).map_err(|e| e.to_string())?;
            w.write_all(&buf).map_err(|e| e.to_string())?;
        }
        w.finish().map_err(|e| e.to_string())?;
    }
    Ok(out.into_inner())
}

/// Put new jar mods in order: libraries first (before everything), then the
/// list as it was, then the other new ones smallest first, so big content
/// mods come last and win when two change the same class.
pub fn reorder(safe: &SafePath, inst: &Path, new: &[(String, bool, u64)]) -> crate::Result<()> {
    let current: Vec<String> = jarmods::list(inst).into_iter().map(|m| m.name).collect();
    let is_new = |n: &String| new.iter().any(|(x, ..)| x == n);
    let mut libs: Vec<&(String, bool, u64)> = new.iter().filter(|(_, lib, _)| *lib).collect();
    libs.sort_by_key(|(n, ..)| n.to_lowercase());
    let mut rest: Vec<&(String, bool, u64)> = new.iter().filter(|(_, lib, _)| !*lib).collect();
    rest.sort_by_key(|(_, _, size)| *size);
    let mut order: Vec<String> = libs.iter().map(|(n, ..)| n.clone()).collect();
    order.extend(current.iter().filter(|n| !is_new(n)).cloned());
    order.extend(rest.iter().map(|(n, ..)| n.clone()));
    jarmods::save_order(safe, inst, &order)
}

/// Sort what is already in `mods/`: jar mods found there move to the Jar
/// mods list, mods in a wrapper folder are re-packed. Returns the report.
pub fn tidy(safe: &SafePath, inst: &Path) -> Report {
    let mut report = Report::default();
    let mut new_jarmods = Vec::new();
    for path in mldeps::mod_files(&inst.join("mods")) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let Some(c) = mldeps::read_archive(&bytes) else { continue };
        let names: Vec<String> = zip::ZipArchive::new(std::io::Cursor::new(&bytes))
            .map(|z| z.file_names().map(str::to_string).collect())
            .unwrap_or_default();
        let (root, _) = jarmods::jar_root(&names);
        if c.jar_mod {
            match jarmods::move_from_mods(safe, inst, &name) {
                Ok(n) => {
                    new_jarmods.push((n.clone(), is_library(&c), bytes.len() as u64));
                    report.done.push((name, vec![Placed::JarMod { name: n, library: is_library(&c), folder: None }]));
                }
                Err(e) => report.errors.push((name, e.to_string())),
            }
        } else if !root.is_empty() && !names.iter().any(|n| n.ends_with(".class") && !n.contains('/')) {
            let res = repack(&bytes, &root).and_then(|z| {
                safe.trash_file(&path).map_err(|e| e.to_string())?;
                safe.create_new(&path, &z).map_err(|e| e.to_string())
            });
            match res {
                Ok(()) => report.done.push((name.clone(), vec![Placed::Repacked { name, folder: root }])),
                Err(e) => report.errors.push((name, e)),
            }
        }
    }
    if !new_jarmods.is_empty() {
        if let Err(e) = reorder(safe, inst, &new_jarmods) {
            report.errors.push(("Jar mods order".into(), e.to_string()));
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut c = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut c);
            for (n, d) in entries {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(d).unwrap();
            }
            z.finish().unwrap();
        }
        c.into_inner()
    }

    /// A class file naming `name` (enough to be read as one).
    fn class(name: &str) -> Vec<u8> {
        let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 50, 0, 3];
        out.push(1);
        out.extend((name.len() as u16).to_be_bytes());
        out.extend(name.as_bytes());
        out.extend([7, 0, 1]);
        out
    }

    struct T {
        _d: tempfile::TempDir,
        safe: SafePath,
        inst: PathBuf,
        src: PathBuf,
    }

    fn t() -> T {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let inst = safe.root().join("instances/Old");
        let src = safe.root().join("downloads");
        std::fs::create_dir_all(inst.join("mods")).unwrap();
        std::fs::create_dir_all(&src).unwrap();
        T { _d: d, safe, inst, src }
    }

    fn put(t: &T, name: &str, bytes: Vec<u8>) -> PathBuf {
        let p = t.src.join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }

    #[test]
    fn every_kind_of_download_goes_where_it_works() {
        let t = t();
        let c = |n: &str| class(n);
        let files = vec![
            // plain ModLoader mod
            put(&t, "Gaia.zip", zip(&[("mod_Gaia.class", &c("mod_Gaia")), ("EntityGaia.class", &c("EntityGaia"))])),
            // a library jar mod (obfuscated game classes too)
            put(&t, "ModLoaderMP.zip", zip(&[("BaseModMp.class", &c("BaseModMp")), ("ModLoaderMp.class", &c("ModLoaderMp")), ("adl.class", &c("adl"))])),
            // a small fix
            put(&t, "Fix.zip", zip(&[("nl.class", &c("nl"))])),
            // a big content jar mod in a named folder, with sources next to it
            put(
                &t,
                "BTW.zip",
                zip(&[
                    ("readme.txt", b"hi"),
                    ("BTWConfig.txt", b"fcBlockCrucibleID=253\n"),
                    ("FORGE-SRC/x.java", b"x"),
                    ("MINECRAFT-JAR/abc.class", &c("abc")),
                    ("MINECRAFT-JAR/mod_FCBetterThanWolves.class", &c("mod_FCBetterThanWolves")),
                    ("MINECRAFT-JAR/FCBlockAnvil.class", &[7u8; 4000]),
                ]),
            ),
            // classes in a wrapper folder
            put(&t, "ComputerCraft.zip", zip(&[("ComputerCraft/mod_CC.class", &c("mod_CC")), ("ComputerCraft/dan200/X.class", &c("dan200/X"))])),
            // a wrapper around the real zip, with sounds
            put(
                &t,
                "ee.zip",
                zip(&[
                    ("mods/EE.zip", &zip(&[("mod_EE.class", &c("mod_EE"))])),
                    ("resources/mod/sound/flash.ogg", b"ogg"),
                ]),
            ),
            put(&t, "notes.zip", zip(&[("readme.txt", b"nothing")])),
        ];
        let r = setup(&t.safe, &t.inst, &files);
        println!("{}", r.summary());
        assert!(t.inst.join("mods/Gaia.zip").is_file());
        assert!(t.inst.join("mods/EE.zip").is_file(), "the inner zip");
        assert!(t.inst.join("resources/mod/sound/flash.ogg").is_file());
        assert!(t.inst.join("BTWConfig.txt").is_file(), "the mod's config, in the game folder");
        assert!(!t.inst.join("readme.txt").exists(), "readmes stay out");
        // re-packed: classes at the top now
        let cc = crate::zip_entry_names(&t.inst.join("mods/ComputerCraft.zip")).unwrap();
        assert!(cc.contains(&"mod_CC.class".to_string()) && cc.contains(&"dan200/X.class".to_string()), "{cc:?}");
        // jar mods: library first, then the small fix, the big mod last
        let order: Vec<String> = jarmods::list(&t.inst).into_iter().map(|m| m.name).collect();
        assert_eq!(order, ["ModLoaderMP.zip", "Fix.zip", "BTW.zip"]);
        assert!(r.done.iter().any(|(f, p)| f == "ModLoaderMP.zip" && matches!(p[0], Placed::JarMod { library: true, .. })));
        assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
        assert_eq!(r.errors[0].0, "notes.zip");
        // a second time: nothing replaced
        let again = setup(&t.safe, &t.inst, &files[..1]);
        assert!(matches!(again.done[0].1[0], Placed::AlreadyThere(_)));
    }

    #[test]
    fn sources_and_patches_stay_out_of_the_game_jar() {
        for (rel, skip) in [
            ("src/Foo.java", true),
            ("patches_client/cu.patch", true),
            ("FORGE-SRC/x.txt", true),
            ("cu.class", false),
            ("mod/sound/a.ogg", false),
            ("net/minecraft/src/BaseMod.class", false),
        ] {
            assert_eq!(jarmods::skip_entry(rel), skip, "{rel}");
        }
    }

    #[test]
    fn tidy_moves_jar_mods_out_of_mods() {
        let t = t();
        std::fs::write(t.inst.join("mods/MLMP.zip"), zip(&[("BaseModMp.class", &class("BaseModMp")), ("adl.class", &class("adl"))])).unwrap();
        std::fs::write(t.inst.join("mods/Plain.zip"), zip(&[("mod_P.class", &class("mod_P"))])).unwrap();
        let r = tidy(&t.safe, &t.inst);
        // moving needs the recycle bin, which a test machine may not have
        if r.errors.is_empty() {
            assert!(!t.inst.join("mods/MLMP.zip").exists());
        }
        assert!(t.inst.join("jarmods/MLMP.zip").is_file());
        assert!(t.inst.join("mods/Plain.zip").is_file(), "plain mods stay");
    }
}
