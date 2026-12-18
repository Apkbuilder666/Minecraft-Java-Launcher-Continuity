//! Jar mods (experimental): old mods such as ModLoaderMP, PlayerAPI,
//! GuiAPI, AudioMod or the Aether replace Minecraft's own classes, so they
//! go *into* the game jar instead of `mods/`.
//!
//! Each ModLoader instance has a `jarmods/` folder (user data, like
//! `mods/`: files are only added, renamed to `.disabled` or moved to the
//! recycle bin) and an order in `mclaunch-jarmods.json`. Before a launch,
//! the enabled jar mods are merged, in order, on top of the instance's
//! `<mc>-ModLoader` jar (vanilla + ModLoader) into a version of its own:
//!
//! * `versions/<mc>-ModLoader-jarmods-<instance>/…jar`: the merged jar,
//!   `META-INF/` removed. The last jar mod in the list wins when two
//!   replace the same file. A mod whose files sit in a folder inside its
//!   zip (`Aether/Jar/`, `MINECRAFT-JAR/`) is merged from that folder.
//! * `…json`: inherits `<mc>-ModLoader` and pins the merged jar's SHA-1, so
//!   Verify/Repair keep it.
//! * `mclaunch-jarmods.json` (next to them): a fingerprint of the inputs;
//!   nothing is rebuilt while it matches.
//!
//! The shared `<mc>-ModLoader` jar and other instances are never touched.

use std::collections::{BTreeSet, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use mclaunch_core::LauncherPaths;
use mclaunch_safety::{SafePath, SafetyError};
use serde::{Deserialize, Serialize};

use crate::{io_err, LoaderError, Result};

/// The folder inside an instance.
pub const DIR: &str = "jarmods";
/// Order of the jar mods (base file names), inside the instance.
const ORDER_FILE: &str = "mclaunch-jarmods.json";
/// Build fingerprint, inside the built version's folder.
const BUILD_FILE: &str = "mclaunch-jarmods.json";
/// Bumped when the way jars are built changes, so they are rebuilt.
const BUILDER: u32 = 1;

pub fn dir(instance_dir: &Path) -> PathBuf {
    instance_dir.join(DIR)
}

fn base_name(file: &str) -> &str {
    file.strip_suffix(".disabled").unwrap_or(file)
}

/// `.zip` / `.jar`, maybe `.disabled`.
pub fn is_archive_name(file: &str) -> bool {
    let lower = file.to_ascii_lowercase();
    let base = lower.strip_suffix(".disabled").unwrap_or(&lower);
    base.ends_with(".zip") || base.ends_with(".jar")
}

/// One file in `jarmods/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JarMod {
    /// File name on disk (with `.disabled` when off).
    pub file: String,
    /// File name without `.disabled`: its id in the order.
    pub name: String,
    pub enabled: bool,
    pub size: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Order {
    order: Vec<String>,
}

/// The jar mods, in merge order (the last one wins). Files not in the
/// saved order (new ones) come last, by name.
pub fn list(instance_dir: &Path) -> Vec<JarMod> {
    let mut files: Vec<JarMod> = std::fs::read_dir(dir(instance_dir))
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file())
                .filter_map(|e| {
                    let file = e.file_name().to_string_lossy().into_owned();
                    is_archive_name(&file).then(|| JarMod {
                        name: base_name(&file).to_string(),
                        enabled: !file.ends_with(".disabled"),
                        size: e.metadata().map(|m| m.len()).unwrap_or(0),
                        file,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    files.sort_by_key(|m| m.name.to_lowercase());
    let order: Order = mclaunch_core::read_json(&instance_dir.join(ORDER_FILE)).unwrap_or_default();
    let pos = |m: &JarMod| order.order.iter().position(|n| *n == m.name).unwrap_or(usize::MAX);
    files.sort_by_key(pos); // stable: new files keep their name order
    files
}

/// Save the order (base names, first is merged first).
pub fn save_order(safe: &SafePath, instance_dir: &Path, names: &[String]) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&Order { order: names.to_vec() })
        .map_err(|e| LoaderError::Failed(e.to_string()))?;
    safe.write(&instance_dir.join(ORDER_FILE), &bytes)?;
    Ok(())
}

/// Turn a jar mod on (`x.zip.disabled` → `x.zip`) or off. Returns the new
/// file name.
pub fn set_enabled(safe: &SafePath, instance_dir: &Path, file: &str, enabled: bool) -> Result<String> {
    let new = match (enabled, file.ends_with(".disabled")) {
        (true, true) => base_name(file).to_string(),
        (false, false) => format!("{file}.disabled"),
        _ => return Ok(file.to_string()),
    };
    safe.rename_sibling(&dir(instance_dir).join(file), &new)?;
    Ok(new)
}

/// Move a jar mod to the recycle bin.
pub fn remove(safe: &SafePath, instance_dir: &Path, file: &str) -> Result<()> {
    safe.trash_file(&dir(instance_dir).join(file))?;
    Ok(())
}

/// Copy zips/jars from the computer into `jarmods/` (added last). Returns,
/// per file, its name or why it wasn't added.
pub fn import(safe: &SafePath, instance_dir: &Path, files: &[PathBuf]) -> Vec<(String, std::result::Result<String, String>)> {
    let mut out = Vec::new();
    for f in files {
        let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let res = (|| -> std::result::Result<String, String> {
            if !is_archive_name(&name) || name.ends_with(".disabled") {
                return Err("not a .zip or .jar file".into());
            }
            let names = crate::zip_entry_names(f).map_err(|_| "not a readable zip or jar".to_string())?;
            if !names.iter().any(|n| n.ends_with(".class")) {
                return Err("it has no class files, so it isn't a jar mod".into());
            }
            add_file(safe, instance_dir, f, &name)?;
            Ok(name.clone())
        })();
        out.push((name, res));
    }
    out
}

pub(crate) fn add_file(safe: &SafePath, instance_dir: &Path, src: &Path, name: &str) -> std::result::Result<(), String> {
    let taken = list(instance_dir).iter().any(|m| m.name.eq_ignore_ascii_case(name));
    if taken {
        return Err("a jar mod with this name is already in the list".into());
    }
    match safe.copy_new(src, &dir(instance_dir).join(name)) {
        Ok(_) => Ok(()),
        Err(SafetyError::AlreadyExists(_)) => Err("a file with this name is already in jarmods/".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Move a file from `mods/` to the end of the jar mods list (the copy in
/// `mods/` goes to the recycle bin). Returns the jar mod's name.
pub fn move_from_mods(safe: &SafePath, instance_dir: &Path, file: &str) -> Result<String> {
    let src = instance_dir.join("mods").join(file);
    let name = base_name(file).to_string();
    add_file(safe, instance_dir, &src, &name).map_err(LoaderError::Failed)?;
    safe.trash_file(&src)?;
    Ok(name)
}

// ------------------------------------------------------- inside an archive

/// A folder name that means "these files go into minecraft.jar".
fn is_jar_folder(component: &str) -> bool {
    let n: String = component.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    !n.contains("server") && matches!(n.as_str(), "jar" | "jars" | "minecraftjar" | "clientjar" | "intominecraftjar" | "minecraftjarfiles")
}

/// Where a jar mod's files start inside its archive (`""`, `Aether/Jar/`,
/// `MINECRAFT-JAR/`, `ComputerCraft/`), and whether a folder was named as
/// the game jar's contents.
pub fn jar_root(names: &[String]) -> (String, bool) {
    // 1. a folder named like the game jar (not the server's)
    let mut named: Option<String> = None;
    for n in names {
        let parts: Vec<&str> = n.split('/').collect();
        for depth in 0..parts.len().saturating_sub(1) {
            if is_jar_folder(parts[depth]) {
                let prefix = format!("{}/", parts[..=depth].join("/"));
                if named.as_ref().is_none_or(|p| prefix.matches('/').count() < p.matches('/').count()) {
                    named = Some(prefix);
                }
                break;
            }
        }
    }
    if let Some(p) = named {
        return (p, true);
    }
    let classes: Vec<&String> = names
        .iter()
        .filter(|n| n.ends_with(".class") && !n.starts_with("META-INF/"))
        .collect();
    // 2. classes at the top
    if classes.iter().any(|n| !n.contains('/')) {
        return (String::new(), false);
    }
    // 3. the folder holding the mod_ class, else the shallowest class
    // (client folders before server ones); a Java package isn't a wrapper.
    let folder = |n: &&String| n.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let is_server = |d: &String| d.to_ascii_lowercase().contains("server");
    let mut candidates: Vec<String> = classes
        .iter()
        .filter(|n| n.rsplit('/').next().is_some_and(|f| f.starts_with("mod_")))
        .map(folder)
        .collect();
    if candidates.is_empty() {
        candidates = classes.iter().map(folder).collect();
    }
    candidates.sort_by_key(|d| (is_server(d), d.matches('/').count(), d.clone()));
    let Some(base) = candidates.into_iter().next() else {
        return (String::new(), false);
    };
    let top = base.split('/').next().unwrap_or_default();
    let java_package = top.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if java_package {
        (String::new(), false)
    } else {
        (base, false)
    }
}

/// What the builder and the checks need from one jar mod.
#[derive(Debug, Clone, Default)]
pub struct Inspected {
    pub root: String,
    /// Files it puts into the jar (relative to `root`, no `META-INF/`).
    pub entries: Vec<String>,
    /// Minecraft versions its name or readme says it is for.
    pub made_for: BTreeSet<String>,
}

pub(crate) fn skip_entry(rel: &str) -> bool {
    if rel.is_empty() || rel.ends_with('/') || rel.starts_with("META-INF/") || rel.split('/').any(|p| p == "..") {
        return true;
    }
    // source code and patches some downloads carry next to the classes
    let lower = rel.to_ascii_lowercase();
    if [".java", ".patch", ".diff"].iter().any(|e| lower.ends_with(e)) {
        return true;
    }
    let top = lower.split('/').next().unwrap_or_default();
    rel.contains('/') && (matches!(top, "src" | "source" | "sources") || top.starts_with("patches") || top.ends_with("-src") || top.ends_with("_src"))
}

/// Read a jar mod's file list and readme (blocking).
pub fn inspect(path: &Path) -> Result<Inspected> {
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let unreadable = |e: String| LoaderError::Failed(format!("Can't read the jar mod {file_name}: {e}"));
    let f = std::fs::File::open(path).map_err(io_err(path))?;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(f)).map_err(|e| unreadable(e.to_string()))?;
    let names: Vec<String> = z.file_names().map(str::to_string).collect();
    let (root, _) = jar_root(&names);
    let entries = names
        .iter()
        .filter_map(|n| n.strip_prefix(root.as_str()))
        .filter(|rel| !skip_entry(rel))
        .map(str::to_string)
        .collect();
    let mut text = base_name(&file_name).to_lowercase();
    for n in &names {
        let lower = n.to_ascii_lowercase();
        let readme = lower.ends_with(".txt") && (lower.contains("read") || !lower.contains('/') || lower.matches('/').count() <= 1);
        if !readme {
            continue;
        }
        if let Ok(mut e) = z.by_name(n) {
            if e.size() < 256 * 1024 {
                let mut buf = Vec::new();
                if e.read_to_end(&mut buf).is_ok() {
                    text.push('\n');
                    text.push_str(&String::from_utf8_lossy(&buf).to_lowercase());
                }
            }
        }
    }
    Ok(Inspected { root, entries, made_for: made_for(&text) })
}

/// Minecraft versions a jar mod's name or readme names: "Minecraft 1.2.5",
/// "MC Beta 1.7.3", "mcb1.7.3", "for b1.7.3", "Version 1.0.0 of Minecraft". Bare numbers are left out
/// (they are as often the mod's own version).
pub fn made_for(text: &str) -> BTreeSet<String> {
    let lower = text.to_lowercase();
    let re = regex::Regex::new(
        r"(?:\b(?:minecraft|mc)[\s_\-]*(?:version\s*)?((?:beta|alpha)[\s_\-]*\d+\.\d+(?:\.\d+)?(?:_\d+)?|[ab]?\d+\.\d+(?:\.\d+)?(?:_\d+)?)|(?:^|[^a-z0-9.])(b1\.\d+(?:\.\d+)?(?:_\d+)?)\b|\bversion\s+((?:beta\s*)?\d+\.\d+(?:\.\d+)?)\s+of\s+minecraft\b)",
    )
    .expect("valid regex");
    re.captures_iter(&lower)
        .filter_map(|c| c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)))
        .map(|m| mclaunch_core::mojang_style_version(m.as_str()))
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit() || c == 'a' || c == 'b'))
        .collect()
}

// ----------------------------------------------------------------- checks

/// Two jar mods that replace the same classes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub first: String,
    /// Lower in the list: its classes are the ones used.
    pub winner: String,
    pub classes: usize,
    pub example: String,
}

/// What the Mods screen shows about the jar mods list.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub mods: Vec<JarMod>,
    pub conflicts: Vec<Conflict>,
    /// `(file name, warning)`.
    pub warnings: Vec<(String, String)>,
}

/// Look at the enabled jar mods: shared classes and version hints
/// (blocking).
pub fn check(instance_dir: &Path, mc: &str) -> Report {
    let mods = list(instance_dir);
    let mut warnings = Vec::new();
    let mut seen: Vec<(String, HashSet<String>)> = Vec::new();
    let mc = mclaunch_core::mojang_style_version(mc);
    for m in mods.iter().filter(|m| m.enabled) {
        match inspect(&dir(instance_dir).join(&m.file)) {
            Ok(i) => {
                if !i.made_for.is_empty() && !i.made_for.contains(&mc) {
                    let names: Vec<&str> = i.made_for.iter().map(String::as_str).collect();
                    warnings.push((
                        m.name.clone(),
                        format!(
                            "Looks made for Minecraft {} (its name or readme says so), and this instance is {mc}",
                            names.join(" / ")
                        ),
                    ));
                }
                let classes = i.entries.into_iter().filter(|e| e.ends_with(".class")).collect();
                seen.push((m.name.clone(), classes));
            }
            Err(e) => warnings.push((m.name.clone(), e.to_string())),
        }
    }
    let mut conflicts = Vec::new();
    for (i, (a, ca)) in seen.iter().enumerate() {
        for (b, cb) in &seen[i + 1..] {
            let mut shared: Vec<&String> = ca.intersection(cb).collect();
            if shared.is_empty() {
                continue;
            }
            shared.sort();
            conflicts.push(Conflict {
                first: a.clone(),
                winner: b.clone(),
                classes: shared.len(),
                example: shared[0].clone(),
            });
        }
    }
    Report { mods, conflicts, warnings }
}

// ------------------------------------------------------------------ build

/// The version id an instance's jar is built as: `1.5.2-ModLoader-jarmods-
/// my-pack-1a2b3c`.
pub fn version_id(base_version: &str, instance: &str) -> String {
    let mut slug = String::new();
    for c in instance.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(24).collect();
    // FNV-1a: two names with the same slug still get different ids
    let mut h: u32 = 0x811c_9dc5;
    for b in instance.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    let slug = if slug.is_empty() { "instance".to_string() } else { slug.trim_end_matches('-').to_string() };
    format!("{base_version}-jarmods-{slug}-{:06x}", h & 0xff_ffff)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    /// The version to launch.
    pub version_id: String,
    /// False when the jar from last time still fits.
    pub rebuilt: bool,
    /// Jar mods merged, in order.
    pub merged: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
struct Fingerprint {
    builder: u32,
    base: String,
    base_sha1: String,
    mods: Vec<(String, String)>,
    jar_sha1: String,
}

/// Build (or reuse) the instance's jar: `base_version`'s jar (vanilla +
/// ModLoader) with the enabled jar mods merged on top, in order. `None`
/// when no jar mod is enabled. Blocking. Fails naming the file that
/// caused it; then nothing should be launched.
pub fn build(paths: &LauncherPaths, safe: &SafePath, instance: &str, base_version: &str) -> Result<Option<Built>> {
    let instance_dir = paths.instance_dir(instance);
    let mods: Vec<JarMod> = list(&instance_dir).into_iter().filter(|m| m.enabled).collect();
    if mods.is_empty() {
        return Ok(None);
    }
    let base_jar = paths.version_jar(base_version);
    if !base_jar.is_file() {
        return Err(LoaderError::Failed(format!(
            "Can't build the jar with jar mods: Minecraft {base_version} is not installed yet"
        )));
    }
    let id = version_id(base_version, instance);
    let out = paths.version_jar(&id);
    let fp_path = paths.version_dir(&id).join(BUILD_FILE);
    let sha = |p: &Path| mclaunch_download::hash::sha1_file(p).map_err(io_err(p));
    let mut want = Fingerprint {
        builder: BUILDER,
        base: base_version.to_string(),
        base_sha1: sha(&base_jar)?,
        mods: Vec::new(),
        jar_sha1: String::new(),
    };
    for m in &mods {
        let p = dir(&instance_dir).join(&m.file);
        want.mods.push((m.name.clone(), sha(&p)?));
    }
    let merged: Vec<String> = mods.iter().map(|m| m.name.clone()).collect();
    if let Ok(old) = mclaunch_core::read_json::<Fingerprint>(&fp_path) {
        let same_inputs = Fingerprint { jar_sha1: String::new(), ..old } == want;
        let jar_ok = out.is_file() && paths.version_json(&id).is_file() && {
            let recorded: Fingerprint = mclaunch_core::read_json(&fp_path).unwrap_or_default();
            sha(&out).is_ok_and(|s| s == recorded.jar_sha1)
        };
        if same_inputs && jar_ok {
            return Ok(Some(Built { version_id: id, rebuilt: false, merged }));
        }
    }
    safe.check_modify(&out)?;
    // The SHA-256 record of the old jar would fail Verify (and offline, the
    // launch): it is made again for the new jar by the next install check.
    safe.remove_file(&paths.integrity_file(&id))?;
    let layers: Vec<(String, PathBuf)> =
        mods.iter().map(|m| (m.name.clone(), dir(&instance_dir).join(&m.file))).collect();
    let (jar_sha1, size) = merge(&base_jar, &layers, &out)?;
    // the version: inherits the ModLoader version, pins this jar
    let parent: serde_json::Value = mclaunch_core::read_json(&paths.version_json(base_version)).unwrap_or_default();
    let mut profile = serde_json::json!({
        "id": id,
        "inheritsFrom": base_version,
        "downloads": {"client": {"sha1": jar_sha1, "size": size, "url": ""}},
    });
    if let Some(kind) = parent.get("type") {
        profile["type"] = kind.clone();
    }
    let json = serde_json::to_vec_pretty(&profile).map_err(|e| LoaderError::Failed(e.to_string()))?;
    safe.write(&paths.version_json(&id), &json)?;
    want.jar_sha1 = jar_sha1;
    let fp = serde_json::to_vec_pretty(&want).map_err(|e| LoaderError::Failed(e.to_string()))?;
    safe.write(&fp_path, &fp)?;
    tracing::info!(%id, mods = merged.len(), "jar mods merged");
    Ok(Some(Built { version_id: id, rebuilt: true, merged }))
}

/// `base` with `layers` (later wins) written to `out`, `META-INF/` left
/// out. Returns the jar's SHA-1 and size.
pub fn merge(base: &Path, layers: &[(String, PathBuf)], out: &Path) -> Result<(String, u64)> {
    let open = |name: &str, p: &Path| -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>> {
        let f = std::fs::File::open(p).map_err(|e| LoaderError::Failed(format!("Can't open the jar mod {name}: {e}")))?;
        zip::ZipArchive::new(std::io::BufReader::new(f))
            .map_err(|e| LoaderError::Failed(format!("The jar mod {name} is not a readable zip: {e}")))
    };
    let tmp = out.with_extension("jar.part");
    if let Some(d) = tmp.parent() {
        std::fs::create_dir_all(d).map_err(io_err(d))?;
    }
    let result = (|| -> Result<()> {
        let file = std::fs::File::create(&tmp).map_err(io_err(&tmp))?;
        let mut z = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut written: HashSet<String> = HashSet::new();
        let mut buf = Vec::new();
        // last layer first: the first copy of a file written is the one kept
        for (name, path) in layers.iter().rev() {
            let mut a = open(name, path)?;
            let names: Vec<String> = a.file_names().map(str::to_string).collect();
            let (root, _) = jar_root(&names);
            for i in 0..a.len() {
                let mut e = a
                    .by_index(i)
                    .map_err(|e| LoaderError::Failed(format!("The jar mod {name} is damaged: {e}")))?;
                let Some(rel) = e.name().strip_prefix(root.as_str()).map(str::to_string) else { continue };
                if skip_entry(&rel) || written.contains(&rel) {
                    continue;
                }
                buf.clear();
                e.read_to_end(&mut buf)
                    .map_err(|err| LoaderError::Failed(format!("The jar mod {name} is damaged ({rel}): {err}")))?;
                z.start_file(rel.as_str(), opts)
                    .map_err(|e| LoaderError::Failed(format!("writing the jar: {e}")))?;
                z.write_all(&buf).map_err(io_err(&tmp))?;
                written.insert(rel);
            }
        }
        let base_name = base.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut b = open(&base_name, base)?;
        for i in 0..b.len() {
            let mut e = b.by_index(i).map_err(|e| LoaderError::Failed(format!("{base_name} is damaged: {e}")))?;
            let rel = e.name().to_string();
            if skip_entry(&rel) || written.contains(&rel) {
                continue;
            }
            buf.clear();
            e.read_to_end(&mut buf).map_err(io_err(base))?;
            z.start_file(rel.as_str(), opts).map_err(|e| LoaderError::Failed(format!("writing the jar: {e}")))?;
            z.write_all(&buf).map_err(io_err(&tmp))?;
            written.insert(rel);
        }
        z.finish().map_err(|e| LoaderError::Failed(format!("writing the jar: {e}")))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    let bytes = std::fs::read(&tmp).map_err(io_err(&tmp))?;
    let sha1 = mclaunch_download::hash::sha1_bytes(&bytes);
    let size = bytes.len() as u64;
    std::fs::rename(&tmp, out).map_err(io_err(out))?;
    Ok((sha1, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).unwrap();
        }
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, b) in entries {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn finds_where_the_jar_files_are() {
        assert_eq!(jar_root(&names(&["BaseModMp.class", "dw.class"])), (String::new(), false));
        assert_eq!(
            jar_root(&names(&["Aether_1.04/READ ME.txt", "Aether_1.04/Jar/mod_Aether.class", "Aether_1.04/Resources/mod/music/a.ogg"])),
            ("Aether_1.04/Jar/".to_string(), true)
        );
        assert_eq!(
            jar_root(&names(&["readme.txt", "MINECRAFT_SERVER-JAR/a.class", "MINECRAFT-JAR/a.class"])),
            ("MINECRAFT-JAR/".to_string(), true)
        );
        assert_eq!(jar_root(&names(&["ComputerCraft/mod_CC.class", "ComputerCraft/dan200/x.class"])), ("ComputerCraft/".to_string(), false));
        // classes only in Java packages: the zip's top is the root
        assert_eq!(jar_root(&names(&["net/minecraft/src/X.class", "net/minecraft/src/Y.class"])), (String::new(), false));
        assert_eq!(jar_root(&names(&["Client/aaa.class", "Server/aaa.class"])), ("Client/".to_string(), false));
    }

    #[test]
    fn reads_which_minecraft_a_mod_is_for() {
        let v = |t: &str| made_for(t).into_iter().collect::<Vec<_>>();
        assert_eq!(v("PlayerAPI for Minecraft 1.2.5"), vec!["1.2.5"]);
        assert_eq!(v("MouseTweaks-ModLoader-mcb1.7.3-2.7.2"), vec!["b1.7.3"]);
        assert_eq!(v("Requires Minecraft Beta 1.7.3"), vec!["b1.7.3"]);
        assert_eq!(v("works on mc 1.0.0"), vec!["1.0"]);
        assert_eq!(v("SprintMod for b1.7.3"), vec!["b1.7.3"]);
        assert_eq!(v("This mod is compatible with Version 1.0.0 of Minecraft"), vec!["1.0"]);
        // the mod's own version is not a Minecraft version
        assert!(v("Aether 1.0.0 v1.04_1 Final").is_empty());
        assert!(v("ModLoaderMP 1.2.5 v1").is_empty());
    }

    #[test]
    fn version_ids_per_instance() {
        let a = version_id("1.5.2-ModLoader", "My Pack!");
        assert!(a.starts_with("1.5.2-ModLoader-jarmods-my-pack-"), "{a}");
        assert_ne!(a, version_id("1.5.2-ModLoader", "My Pack?"), "same slug, other instance");
        assert!(mclaunch_safety::is_plain_name(&version_id("b1.7.3-ModLoader", "Ü ber / ..")));
    }

    struct Setup {
        _d: tempfile::TempDir,
        paths: LauncherPaths,
        safe: SafePath,
        inst: PathBuf,
    }

    fn setup() -> Setup {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let paths = LauncherPaths::new(root.clone());
        let safe = SafePath::new(&root).unwrap();
        paths.ensure_layout().unwrap();
        // the ModLoader version: vanilla with ModLoader, signed
        std::fs::create_dir_all(paths.version_dir("1.2.5-ModLoader")).unwrap();
        zip_with(
            &paths.version_jar("1.2.5-ModLoader"),
            &[("META-INF/MANIFEST.MF", b"m"), ("ModLoader.class", b"ml"), ("aaa.class", b"vanilla"), ("bbb.class", b"vanilla"), ("title.png", b"v")],
        );
        std::fs::write(
            paths.version_json("1.2.5-ModLoader"),
            r#"{"id":"1.2.5-ModLoader","inheritsFrom":"1.2.5","type":"release","downloads":{"client":{"sha1":"x","size":1,"url":""}}}"#,
        )
        .unwrap();
        let inst = paths.instance_dir("Pack");
        std::fs::create_dir_all(dir(&inst)).unwrap();
        Setup { _d: d, paths, safe, inst }
    }

    fn read(jar: &Path, name: &str) -> Option<Vec<u8>> {
        crate::read_zip_entry(jar, name).unwrap()
    }

    #[test]
    fn merges_in_order_from_wrapper_folders_without_meta_inf() {
        let s = setup();
        assert!(build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().is_none(), "nothing to merge");
        // A: at the top, signed; B: inside a wrapper folder with a readme
        zip_with(&dir(&s.inst).join("A.zip"), &[("META-INF/A.SF", b"sig"), ("aaa.class", b"A"), ("ccc.class", b"A")]);
        zip_with(
            &dir(&s.inst).join("B.zip"),
            &[("B 1.0/READ ME.txt", b"hi"), ("B 1.0/Jar/aaa.class", b"B"), ("B 1.0/Jar/mod_B.class", b"B"), ("B 1.0/Resources/x.ogg", b"o")],
        );
        save_order(&s.safe, &s.inst, &names(&["A.zip", "B.zip"])).unwrap();
        let built = build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap();
        assert!(built.rebuilt);
        assert_eq!(built.merged, names(&["A.zip", "B.zip"]));
        let jar = s.paths.version_jar(&built.version_id);
        assert_eq!(read(&jar, "aaa.class").unwrap(), b"B", "last one wins");
        assert_eq!(read(&jar, "ccc.class").unwrap(), b"A");
        assert_eq!(read(&jar, "mod_B.class").unwrap(), b"B", "from inside B 1.0/Jar/");
        assert_eq!(read(&jar, "bbb.class").unwrap(), b"vanilla");
        assert_eq!(read(&jar, "ModLoader.class").unwrap(), b"ml");
        let all = crate::zip_entry_names(&jar).unwrap();
        assert!(!all.iter().any(|n| n.starts_with("META-INF")), "{all:?}");
        assert!(!all.iter().any(|n| n.contains("READ ME") || n.contains("x.ogg")), "only the Jar folder: {all:?}");
        // the version pins the jar and inherits the ModLoader version
        let v = mclaunch_core::version::load_resolved(&s.paths, &built.version_id);
        let json: serde_json::Value = mclaunch_core::read_json(&s.paths.version_json(&built.version_id)).unwrap();
        assert_eq!(json["inheritsFrom"], "1.2.5-ModLoader");
        assert_eq!(json["downloads"]["client"]["sha1"], mclaunch_download::hash::sha1_file(&jar).unwrap());
        assert_eq!(json["type"], "release");
        drop(v);
        // the shared ModLoader jar is untouched
        assert_eq!(read(&s.paths.version_jar("1.2.5-ModLoader"), "aaa.class").unwrap(), b"vanilla");

        // The other order: A wins.
        save_order(&s.safe, &s.inst, &names(&["B.zip", "A.zip"])).unwrap();
        let b2 = build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap();
        assert!(b2.rebuilt);
        assert_eq!(read(&jar, "aaa.class").unwrap(), b"A");
        // Turned off: left out.
        set_enabled(&s.safe, &s.inst, "A.zip", false).unwrap();
        build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap();
        assert_eq!(read(&jar, "aaa.class").unwrap(), b"B");
        assert!(read(&jar, "ccc.class").is_none());
    }

    #[test]
    fn rebuilds_only_when_something_changed() {
        let s = setup();
        zip_with(&dir(&s.inst).join("A.zip"), &[("aaa.class", b"A")]);
        let first = build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap();
        assert!(first.rebuilt);
        let jar = s.paths.version_jar(&first.version_id);
        let again = build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap();
        assert!(!again.rebuilt, "same inputs: reused");
        // a jar mod's content changed; the old jar's SHA-256 record goes
        let record = s.paths.integrity_file(&first.version_id);
        std::fs::create_dir_all(record.parent().unwrap()).unwrap();
        std::fs::write(&record, b"old").unwrap();
        zip_with(&dir(&s.inst).join("A.zip"), &[("aaa.class", b"A2")]);
        assert!(build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap().rebuilt);
        assert!(!record.exists(), "stale integrity record removed");
        assert_eq!(read(&jar, "aaa.class").unwrap(), b"A2");
        // the ModLoader jar changed (rebuilt or repaired)
        zip_with(&s.paths.version_jar("1.2.5-ModLoader"), &[("ModLoader.class", b"ml2"), ("bbb.class", b"vanilla")]);
        assert!(build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap().rebuilt);
        assert_eq!(read(&jar, "ModLoader.class").unwrap(), b"ml2");
        // the built jar was damaged: rebuilt
        std::fs::write(&jar, b"broken").unwrap();
        assert!(build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap().rebuilt);
        assert!(!build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap().unwrap().rebuilt);
    }

    #[test]
    fn a_broken_jar_mod_is_named_and_nothing_is_built() {
        let s = setup();
        zip_with(&dir(&s.inst).join("Good.zip"), &[("aaa.class", b"G")]);
        std::fs::write(dir(&s.inst).join("Broken.zip"), b"not a zip").unwrap();
        let e = build(&s.paths, &s.safe, "Pack", "1.2.5-ModLoader").unwrap_err().to_string();
        assert!(e.contains("Broken.zip"), "{e}");
        let id = version_id("1.2.5-ModLoader", "Pack");
        assert!(!s.paths.version_json(&id).exists());
        assert!(!s.paths.version_jar(&id).exists());
    }

    #[test]
    fn list_order_import_toggle_remove_and_checks() {
        let s = setup();
        let src = s.paths.root.join("src");
        zip_with(&src.join("ModLoaderMP 1.2.5.zip"), &[("BaseModMp.class", b"1"), ("dw.class", b"1")]);
        zip_with(&src.join("PlayerAPI.zip"), &[("PlayerAPI.class", b"2"), ("dw.class", b"2")]);
        zip_with(&src.join("Old.zip"), &[("readme.txt", b"For Minecraft Beta 1.7.3"), ("abc.class", b"3")]);
        zip_with(&src.join("pack.zip"), &[("pack.png", b"p")]);
        let files: Vec<PathBuf> = ["ModLoaderMP 1.2.5.zip", "PlayerAPI.zip", "Old.zip", "pack.zip"].iter().map(|n| src.join(n)).collect();
        let res = import(&s.safe, &s.inst, &files);
        assert!(res[..3].iter().all(|(_, r)| r.is_ok()), "{res:?}");
        assert!(res[3].1.is_err(), "no classes: not a jar mod");
        assert!(import(&s.safe, &s.inst, &files[..1])[0].1.is_err(), "already there");
        let order: Vec<String> = list(&s.inst).into_iter().map(|m| m.name).collect();
        assert_eq!(order, names(&["ModLoaderMP 1.2.5.zip", "Old.zip", "PlayerAPI.zip"]));
        save_order(&s.safe, &s.inst, &names(&["PlayerAPI.zip", "ModLoaderMP 1.2.5.zip", "Old.zip"])).unwrap();
        assert_eq!(list(&s.inst)[0].name, "PlayerAPI.zip");

        let r = check(&s.inst, "1.2.5");
        assert_eq!(
            r.conflicts,
            vec![Conflict { first: "PlayerAPI.zip".into(), winner: "ModLoaderMP 1.2.5.zip".into(), classes: 1, example: "dw.class".into() }]
        );
        assert_eq!(r.warnings.len(), 1, "{:?}", r.warnings);
        assert_eq!(r.warnings[0].0, "Old.zip");
        assert!(r.warnings[0].1.contains("b1.7.3"));

        let off = set_enabled(&s.safe, &s.inst, "PlayerAPI.zip", false).unwrap();
        assert_eq!(off, "PlayerAPI.zip.disabled");
        let l = list(&s.inst);
        assert_eq!(l[0].name, "PlayerAPI.zip", "keeps its place when off");
        assert!(!l[0].enabled);
        assert!(check(&s.inst, "1.2.5").conflicts.is_empty(), "off mods don't conflict");
        // jarmods/ is user data: nothing can be overwritten there
        assert!(s.safe.write(&dir(&s.inst).join("Old.zip"), b"x").is_err());
    }

    #[test]
    fn moves_a_jar_mod_out_of_mods() {
        let s = setup();
        zip_with(&s.inst.join("mods/ModLoaderMP.zip"), &[("BaseModMp.class", b"1"), ("dw.class", b"1")]);
        // (the recycle bin may not exist in a test environment)
        match move_from_mods(&s.safe, &s.inst, "ModLoaderMP.zip") {
            Ok(n) => {
                assert_eq!(n, "ModLoaderMP.zip");
                assert!(!s.inst.join("mods/ModLoaderMP.zip").exists());
            }
            Err(e) => assert!(e.to_string().to_lowercase().contains("bin") || e.to_string().contains("trash"), "{e}"),
        }
        assert!(dir(&s.inst).join("ModLoaderMP.zip").is_file());
    }
}
