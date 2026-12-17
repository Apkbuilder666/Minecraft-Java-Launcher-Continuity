//! Risugami's ModLoader, for Minecraft Alpha 1.2.6 to 1.6.2.
//!
//! ModLoader is a "jar mod": its classes replace classes inside the
//! Minecraft jar. It is not published on Modrinth or CurseForge, so (like
//! OptiFine) the user imports the ModLoader zip for their version and the
//! launcher builds the version:
//!
//! * `versions/<mc>-ModLoader/<mc>-ModLoader.jar`: the vanilla jar with the
//!   ModLoader classes merged in and `META-INF/` (Mojang's signature)
//!   removed, as the ModLoader install instructions say.
//! * `versions/<mc>-ModLoader/<mc>-ModLoader.json`: inherits the vanilla
//!   profile and pins the patched jar's SHA-1, so Verify/Repair keep it
//!   instead of replacing it with the vanilla jar.
//!
//! * The game starts through `mclaunch.LegacyLaunch` (a tiny launcher
//!   class, source in `crates/loaders/java/`) instead of LaunchWrapper:
//!   LaunchWrapper gives classes a `jar:` code source, and ModLoader fails
//!   with "URI is not hierarchical" when it turns that into a file path.
//!
//! Mods then go into the instance's `mods/` folder.

use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use mclaunch_core::{LauncherPaths, Progress, ProgressFn, VersionManifest};
use mclaunch_safety::{SafePath, SafetyError};

use crate::{io_err, zip_entry_names, LoaderError, LoaderVersion, Loaders, Result};

/// First and last Minecraft release dates ModLoader exists for (Alpha
/// 1.2.6, 2010-12-02, to 1.6.2, 2013-07-05). Versions in between are offered once a matching zip is
/// imported.
pub const FIRST_RELEASE: &str = "2010-12-02";
pub const LAST_RELEASE: &str = "2013-07-05";

/// The legacy launcher class (Java 8 bytecode), see `java/mclaunch/LegacyLaunch.java`.
const LEGACY_LAUNCH_JAR: &[u8] = include_bytes!("../assets/legacylaunch.jar");
const LEGACY_LAUNCH_LIB: &str = "mclaunch:legacylaunch:1";
const LEGACY_LAUNCH_PATH: &str = "mclaunch/legacylaunch/1/legacylaunch-1.jar";
pub const LEGACY_MAIN: &str = "mclaunch.LegacyLaunch";

/// Where imported ModLoader zips are kept.
pub fn modloader_dir(paths: &LauncherPaths) -> PathBuf {
    paths.loaders_dir().join("modloader")
}

/// Is a Minecraft version with this release time one ModLoader was made for?
pub fn supported_release(release_time: &str) -> bool {
    let day = release_time.get(..10).unwrap_or(release_time);
    (FIRST_RELEASE..=LAST_RELEASE).contains(&day)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModLoaderInfo {
    /// Minecraft version, e.g. `1.5.2` or `b1.7.3`.
    pub mc: String,
    /// File name in `loaders/modloader/`.
    pub file_name: String,
}

/// `ModLoader 1.5.2` / `ModLoader b1.7.3` found in `ModLoader.class`.
fn version_in_class(bytes: &[u8]) -> Option<String> {
    let needle = b"ModLoader ";
    let mut i = 0;
    while let Some(pos) = bytes[i..].windows(needle.len()).position(|w| w == needle) {
        let mut start = i + pos + needle.len();
        // `ModLoader Beta 1.7.3`, `ModLoader Alpha 1.2.6`
        let mut word = "";
        for (w, prefix) in [(&b"Beta "[..], "Beta "), (b"Alpha ", "Alpha ")] {
            if bytes[start..].len() >= w.len() && bytes[start..start + w.len()].eq_ignore_ascii_case(w) {
                start += w.len();
                word = prefix;
            }
        }
        let v: String = bytes[start..]
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'.' || **b == b'_')
            .map(|b| *b as char)
            .collect();
        let v = v.trim_end_matches(['.', '_']).to_string();
        if v.chars().any(|c| c.is_ascii_digit()) && v.contains('.') {
            return Some(format!("{word}{v}"));
        }
        i = start;
    }
    None
}

/// `ModLoader 1.5.2.zip`, `ModLoader-b1.7.3.zip`, `modloader_1.2.5.zip`.
fn version_in_name(file_name: &str) -> Option<String> {
    let lower = file_name.to_ascii_lowercase();
    let rest = lower.strip_prefix("modloader")?;
    let rest = rest.trim_start_matches([' ', '-', '_', 'v']);
    let (word, rest) = ["beta", "alpha"]
        .iter()
        .find_map(|w| {
            let r = rest.strip_prefix(w)?;
            Some((format!("{w} "), r.trim_start_matches([' ', '-', '_'])))
        })
        .unwrap_or((String::new(), rest));
    let v: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '_')
        .collect();
    let v = v.trim_end_matches(".zip").trim_end_matches(".jar").trim_end_matches('.').to_string();
    (v.contains('.') && v.chars().any(|c| c.is_ascii_digit())).then(|| format!("{word}{v}"))
}

/// The Minecraft version (as Mojang's version list names it) for a version
/// read from a ModLoader zip: `1.0.0` → `1.0`, `Beta 1.7.3` → `b1.7.3`. With
/// the version list, the id must be in it; a bare number that isn't (`1.7.3`)
/// may be a Beta or Alpha one from ModLoader's years (`b1.7.3`). Without the
/// list, the Mojang-style form is trusted. On failure, the ids tried.
pub fn match_version(read: &str, manifest: Option<&VersionManifest>) -> std::result::Result<String, Vec<String>> {
    let canonical = mclaunch_core::mojang_style_version(read);
    let Some(m) = manifest else {
        return Ok(canonical);
    };
    // As written (Mojang's way first), then, for a bare number, the Beta
    // and Alpha versions it may mean (`1.7.3` for `b1.7.3`).
    let mut written: Vec<String> = vec![canonical.clone()];
    if read.trim() != canonical {
        written.push(read.trim().to_string());
    }
    let mut tried = written.clone();
    if canonical.starts_with(|c: char| c.is_ascii_digit()) {
        tried.push(format!("b{canonical}"));
        tried.push(format!("a{canonical}"));
    }
    // A version from ModLoader's years wins (Mojang also has a 1.7.3, from
    // late 2013, long after ModLoader), else the version as written.
    let in_years = |id: &&String| m.get(id).is_some_and(|e| supported_release(&e.release_time));
    let listed = |id: &&String| m.get(id).is_some();
    if let Some(id) = tried.iter().find(in_years).or_else(|| written.iter().find(listed)) {
        return Ok(id.clone());
    }
    Err(tried)
}

/// The error for a version that matched nothing.
fn no_match(read: &str, tried: &[String]) -> LoaderError {
    LoaderError::Failed(format!(
        "This ModLoader zip says it is for Minecraft \"{read}\", but Mojang's version list has no such version (tried {}). Rename the zip like \"ModLoader 1.2.5.zip\" with the right Minecraft version and import it again.",
        tried.join(", ")
    ))
}

/// [`match_version`] with Mojang's version list fetched (or cached), for
/// installing: the Minecraft version to install under ModLoader.
pub async fn resolve_for_install(installer: &mclaunch_download::Installer, mc: &str) -> Result<String> {
    let manifest = installer.fetch_manifest().await.ok().map(|(m, _)| m);
    match_version(mc, manifest.as_ref()).map_err(|tried| no_match(mc, &tried))
}

/// Folder inside the zip that holds `ModLoader.class` (`""` for the root).
fn class_prefix(names: &[String]) -> Option<String> {
    names
        .iter()
        .find(|n| *n == "ModLoader.class" || n.ends_with("/ModLoader.class"))
        .map(|n| n.trim_end_matches("ModLoader.class").to_string())
        .filter(|p| p.matches('/').count() <= 1)
}

/// Read a ModLoader zip: which Minecraft version it is for (Mojang's id,
/// checked against `manifest` when there is one).
pub fn inspect(path: &Path, manifest: Option<&VersionManifest>) -> Result<String> {
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let names = zip_entry_names(path)?;
    let prefix = class_prefix(&names).ok_or_else(|| {
        LoaderError::Failed(format!("{file_name} does not contain ModLoader.class: not a ModLoader zip"))
    })?;
    let class = crate::read_zip_entry(path, &format!("{prefix}ModLoader.class"))?.unwrap_or_default();
    let read: Vec<String> = [version_in_class(&class), version_in_name(&file_name)].into_iter().flatten().collect();
    let Some(first) = read.first() else {
        return Err(LoaderError::Failed(format!(
            "Can't tell which Minecraft version {file_name} is for. Rename it like \"ModLoader 1.5.2.zip\" and import it again."
        )));
    };
    // The class's version first, else the file name's.
    let mut tried = Vec::new();
    for v in &read {
        match match_version(v, manifest) {
            Ok(id) => return Ok(id),
            Err(t) => tried.extend(t.into_iter().filter(|t| !tried.contains(t)).collect::<Vec<_>>()),
        }
    }
    Err(no_match(first, &tried))
}

/// Imported ModLoader zips.
pub fn imported(paths: &LauncherPaths) -> Vec<ModLoaderInfo> {
    let mut out: Vec<ModLoaderInfo> = std::fs::read_dir(modloader_dir(paths))
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| {
                    let file_name = e.file_name().to_string_lossy().into_owned();
                    // stored as "ModLoader-<mc>.zip"
                    let stored = file_name.strip_prefix("ModLoader-")?.strip_suffix(".zip")?;
                    // Zips imported as `1.0.0` before are for `1.0`.
                    let mc = mclaunch_core::mojang_style_version(stored);
                    Some(ModLoaderInfo { mc, file_name })
                })
                .collect()
        })
        .unwrap_or_default();
    // One per version: the zip stored under Mojang's id wins over an
    // older `ModLoader-1.0.0.zip`.
    out.sort_by(|a, b| {
        let exact = |i: &ModLoaderInfo| i.file_name != format!("ModLoader-{}.zip", i.mc);
        a.mc.cmp(&b.mc).then(exact(a).cmp(&exact(b)))
    });
    out.dedup_by(|later, first| later.mc == first.mc);
    out
}

/// Loader "versions" for `mc`: the imported ModLoader, if any.
pub fn imported_for(paths: &LauncherPaths, mc: &str) -> Vec<LoaderVersion> {
    let mc = mclaunch_core::mojang_style_version(mc);
    imported(paths)
        .into_iter()
        .filter(|i| i.mc == mc)
        .map(|i| LoaderVersion::new(i.mc, true))
        .collect()
}

/// Copy a ModLoader zip from the computer into `loaders/modloader/`.
pub fn import(paths: &LauncherPaths, safe: &SafePath, src: &Path) -> Result<ModLoaderInfo> {
    // Mojang's version list as last downloaded (the launcher fetches it at
    // start), to match the version the zip names to a real one.
    let manifest: Option<VersionManifest> = mclaunch_core::read_json(&paths.manifest_cache()).ok();
    let mc = inspect(src, manifest.as_ref())?;
    let file_name = format!("ModLoader-{mc}.zip");
    let dest = modloader_dir(paths).join(&file_name);
    match safe.copy_new(src, &dest) {
        Ok(_) => {}
        // a different zip for the same version replaces the old one
        Err(SafetyError::AlreadyExists(_)) => {
            safe.copy_file(src, &dest)?;
        }
        Err(e) => return Err(e.into()),
    }
    Ok(ModLoaderInfo { mc, file_name })
}

/// Merge `modloader` into `vanilla` and write `out` (META-INF dropped).
fn merge_jars(vanilla: &Path, modloader: &Path, out: &Path) -> Result<(String, u64)> {
    let open = |p: &Path| -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>> {
        let f = std::fs::File::open(p).map_err(io_err(p))?;
        zip::ZipArchive::new(std::io::BufReader::new(f))
            .map_err(|e| LoaderError::Failed(format!("{}: {e}", p.display())))
    };
    let mut ml = open(modloader)?;
    let ml_names: Vec<String> = ml.file_names().map(str::to_string).collect();
    let prefix = class_prefix(&ml_names).unwrap_or_default();
    let mut van = open(vanilla)?;
    let tmp = out.with_extension("jar.part");
    if let Some(dir) = tmp.parent() {
        std::fs::create_dir_all(dir).map_err(io_err(dir))?;
    }
    let file = std::fs::File::create(&tmp).map_err(io_err(&tmp))?;
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let zerr = |e: zip::result::ZipError| LoaderError::Failed(format!("writing the ModLoader jar: {e}"));
    let skip = |name: &str| name.starts_with("META-INF/") || name.ends_with('/');

    // ModLoader's classes (relative to the folder holding ModLoader.class)
    let mut written = HashSet::new();
    let mut buf = Vec::new();
    for i in 0..ml.len() {
        let mut e = ml.by_index(i).map_err(|e| LoaderError::Failed(e.to_string()))?;
        let Some(name) = e.name().strip_prefix(prefix.as_str()).map(str::to_string) else { continue };
        if skip(&name) || name.is_empty() || name.contains("..") {
            continue;
        }
        buf.clear();
        e.read_to_end(&mut buf).map_err(io_err(modloader))?;
        z.start_file(name.as_str(), opts).map_err(zerr)?;
        z.write_all(&buf).map_err(io_err(&tmp))?;
        written.insert(name);
    }
    // then every vanilla entry ModLoader didn't replace
    for i in 0..van.len() {
        let mut e = van.by_index(i).map_err(|e| LoaderError::Failed(e.to_string()))?;
        let name = e.name().to_string();
        if skip(&name) || written.contains(&name) {
            continue;
        }
        buf.clear();
        e.read_to_end(&mut buf).map_err(io_err(vanilla))?;
        z.start_file(name.as_str(), opts).map_err(zerr)?;
        z.write_all(&buf).map_err(io_err(&tmp))?;
    }
    z.finish().map_err(zerr)?;
    let bytes = std::fs::read(&tmp).map_err(io_err(&tmp))?;
    let sha1 = mclaunch_download::hash::sha1_bytes(&bytes);
    let size = bytes.len() as u64;
    std::fs::rename(&tmp, out).map_err(io_err(out))?;
    Ok((sha1, size))
}

/// Build the `<mc>-ModLoader` version from the imported zip. Minecraft `mc`
/// must already be installed.
pub async fn install(l: &Loaders, mc: &str, progress: &ProgressFn) -> Result<String> {
    let mc = &mclaunch_core::mojang_style_version(mc);
    let paths = l.paths().clone();
    let info = imported(&paths)
        .into_iter()
        .find(|i| &i.mc == mc)
        .ok_or_else(|| LoaderError::Failed(format!("Import the ModLoader zip for Minecraft {mc} first")))?;
    let vanilla = paths.version_jar(mc);
    if !vanilla.is_file() {
        return Err(LoaderError::Failed(format!("Minecraft {mc} is not installed")));
    }
    let id = format!("{mc}-ModLoader");
    progress(Progress::stage(format!("Patching the Minecraft {mc} jar with ModLoader")));
    let out = paths.version_jar(&id);
    l.safe().check_modify(&out)?;
    let zip = modloader_dir(&paths).join(&info.file_name);
    let (sha1, size) = {
        let (v, z, o) = (vanilla.clone(), zip.clone(), out.clone());
        tokio::task::spawn_blocking(move || merge_jars(&v, &z, &o))
            .await
            .map_err(|e| LoaderError::Failed(format!("patching crashed: {e}")))??
    };
    // the legacy launcher class
    l.safe().write(&paths.libraries_dir().join(LEGACY_LAUNCH_PATH), LEGACY_LAUNCH_JAR)?;
    let parent = mclaunch_core::VersionJson::load(&paths.version_json(mc))?;
    let kind = serde_json::to_value(parent.kind).unwrap_or(serde_json::Value::Null);
    let mut profile = serde_json::json!({
        "id": id,
        "inheritsFrom": mc,
        // the patched jar: its own checksum, and no download (rebuilt here)
        "downloads": {"client": {"sha1": sha1, "size": size, "url": ""}},
        // start without LaunchWrapper (see the module docs)
        "mainClass": LEGACY_MAIN,
        "libraries": [{"name": LEGACY_LAUNCH_LIB, "url": ""}],
    });
    if !kind.is_null() {
        profile["type"] = kind;
    }
    let bytes = serde_json::to_vec_pretty(&profile).map_err(|e| LoaderError::Failed(e.to_string()))?;
    l.safe().write(&paths.version_json(&id), &bytes)?;
    tracing::info!(%id, "ModLoader version installed");
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_from_names_and_classes() {
        assert_eq!(version_in_name("ModLoader 1.5.2.zip").as_deref(), Some("1.5.2"));
        assert_eq!(version_in_name("ModLoader-b1.7.3.zip").as_deref(), Some("b1.7.3"));
        assert_eq!(version_in_name("modloader_1.2.5.zip").as_deref(), Some("1.2.5"));
        assert_eq!(version_in_name("ModLoader.zip"), None);
        assert_eq!(version_in_name("OptiFine_1.20.zip"), None);
        let class = b"\xca\xfe\xba\xbe....\x00\x10ModLoader 1.4.7\x00\x05other";
        assert_eq!(version_in_class(class).as_deref(), Some("1.4.7"));
        assert_eq!(version_in_class(b"ModLoader is great"), None);
        assert!(supported_release("2013-04-25T15:45:00+00:00")); // 1.5.2
        assert!(supported_release("2011-07-07T22:00:00+00:00")); // b1.7.3
        assert!(!supported_release("2014-09-02T08:24:35+00:00")); // 1.8
        assert!(supported_release("2010-12-02T22:00:00+00:00")); // a1.2.6
        assert!(!supported_release("2010-11-30T22:00:00+00:00")); // a1.2.5
        assert!(supported_release("2013-07-05T13:09:02+00:00")); // 1.6.2
        assert!(!supported_release("2013-09-19T15:52:37+00:00")); // 1.6.4
    }

    fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, b) in entries {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }

    #[tokio::test]
    async fn import_and_install() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let paths = LauncherPaths::new(root.clone());
        let safe = SafePath::new(&root).unwrap();
        // a fake vanilla 1.5.2 (signed) and a ModLoader zip in a folder
        std::fs::create_dir_all(paths.version_dir("1.5.2")).unwrap();
        zip_with(
            &paths.version_jar("1.5.2"),
            &[("META-INF/MOJANG_C.SF", b"sig"), ("aaa.class", b"vanilla"), ("bbb.class", b"vanilla")],
        );
        std::fs::write(
            paths.version_json("1.5.2"),
            r#"{"id":"1.5.2","type":"release","mainClass":"net.minecraft.client.Minecraft","downloads":{"client":{"sha1":"x","size":1,"url":"https://x/c.jar"}},"libraries":[]}"#,
        )
        .unwrap();
        let src = root.join("ModLoader stuff.zip");
        zip_with(&src, &[("ModLoader 1.5.2/ModLoader.class", b"..ModLoader 1.5.2.."), ("ModLoader 1.5.2/aaa.class", b"patched")]);
        let info = import(&paths, &safe, &src).unwrap();
        assert_eq!(info.mc, "1.5.2");
        assert_eq!(imported_for(&paths, "1.5.2").len(), 1);
        assert!(imported_for(&paths, "1.6.4").is_empty());
        // not a ModLoader zip
        let bad = root.join("bad.zip");
        zip_with(&bad, &[("pack.mcmeta", b"{}")]);
        assert!(import(&paths, &safe, &bad).is_err());

        let http = mclaunch_download::Http::new(true).unwrap();
        let l = Loaders::new(mclaunch_download::Installer::new(paths.clone(), safe.clone(), http, 2));
        let progress: ProgressFn = std::sync::Arc::new(|_| {});
        let id = install(&l, "1.5.2", &progress).await.unwrap();
        assert_eq!(id, "1.5.2-ModLoader");
        let jar = paths.version_jar(&id);
        let names = zip_entry_names(&jar).unwrap();
        assert!(names.contains(&"ModLoader.class".to_string()));
        assert!(!names.iter().any(|n| n.starts_with("META-INF")), "signature removed");
        assert_eq!(crate::read_zip_entry(&jar, "aaa.class").unwrap().unwrap(), b"patched");
        assert_eq!(crate::read_zip_entry(&jar, "bbb.class").unwrap().unwrap(), b"vanilla");
        // the profile pins the patched jar
        let resolved = mclaunch_core::version::load_resolved(&paths, &id).unwrap();
        let client = &resolved.merged.downloads["client"];
        assert_eq!(client.sha1, Some(mclaunch_download::hash::sha1_bytes(&std::fs::read(&jar).unwrap())));
        assert_eq!(resolved.merged.client_jar_id(), id);
        assert_eq!(resolved.merged.main_class.as_deref(), Some(LEGACY_MAIN));
        assert!(paths.libraries_dir().join(LEGACY_LAUNCH_PATH).is_file());
        assert!(resolved.merged.libraries.iter().any(|l| l.name == LEGACY_LAUNCH_LIB));
    }

    /// Part of Mojang's version list, as Mojang names the versions.
    fn manifest() -> VersionManifest {
        let entry = |id: &str, time: &str| mclaunch_core::ManifestEntry {
            id: id.into(),
            kind: Default::default(),
            url: format!("https://x/{id}.json"),
            time: time.into(),
            release_time: time.into(),
            sha1: None,
            compliance_level: None,
        };
        VersionManifest {
            latest: Default::default(),
            versions: vec![
                entry("1.7.3", "2013-12-06T13:55:34+00:00"),
                entry("1.7.2", "2013-10-25T13:00:00+00:00"),
                entry("1.6.2", "2013-07-05T13:09:02+00:00"),
                entry("1.5.2", "2013-04-25T15:45:00+00:00"),
                entry("1.2.5", "2012-03-29T22:00:00+00:00"),
                entry("1.0", "2011-11-17T22:00:00+00:00"),
                entry("b1.7.3", "2011-07-07T22:00:00+00:00"),
                entry("b1.0_01", "2010-12-19T22:00:00+00:00"),
                entry("a1.2.6", "2010-12-02T22:00:00+00:00"),
            ],
        }
    }

    #[test]
    fn versions_match_mojangs_list() {
        let m = manifest();
        let ok = |read: &str| match_version(read, Some(&m));
        // ModLoader for 1.0 says "1.0.0"; Mojang calls it "1.0".
        assert_eq!(ok("1.0.0").as_deref(), Ok("1.0"));
        assert_eq!(ok("1.0").as_deref(), Ok("1.0"));
        // Other versions still work.
        assert_eq!(ok("1.2.5").as_deref(), Ok("1.2.5"));
        assert_eq!(ok("1.5.2").as_deref(), Ok("1.5.2"));
        assert_eq!(ok("1.6.2").as_deref(), Ok("1.6.2"));
        assert_eq!(ok("b1.7.3").as_deref(), Ok("b1.7.3"));
        assert_eq!(ok("Beta 1.7.3").as_deref(), Ok("b1.7.3"));
        assert_eq!(ok("b1.0_01").as_deref(), Ok("b1.0_01"));
        assert_eq!(ok("Alpha 1.2.6").as_deref(), Ok("a1.2.6"));
        // A bare Beta number, only from ModLoader's years.
        assert_eq!(ok("1.7.3").as_deref(), Ok("b1.7.3"));
        // Nothing fits: the ids tried are given.
        assert_eq!(ok("1.9.9"), Err(vec!["1.9.9".to_string(), "b1.9.9".into(), "a1.9.9".into()]));
        // Without the list, Mojang's way of writing versions is used.
        assert_eq!(match_version("1.0.0", None).as_deref(), Ok("1.0"));
        assert_eq!(match_version("Beta 1.7.3", None).as_deref(), Ok("b1.7.3"));
        // Read from classes and file names in the "Beta" form too.
        assert_eq!(version_in_class(b"..ModLoader Beta 1.7.3..").as_deref(), Some("Beta 1.7.3"));
        assert_eq!(version_in_name("ModLoader Beta 1.7.3.zip").as_deref(), Some("beta 1.7.3"));
        assert_eq!(version_in_name("ModLoader 1.0.0.zip").as_deref(), Some("1.0.0"));
    }

    #[tokio::test]
    async fn modloader_1_0_0_is_minecraft_1_0() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let paths = LauncherPaths::new(root.clone());
        let safe = SafePath::new(&root).unwrap();
        paths.ensure_layout().unwrap();
        std::fs::write(paths.manifest_cache(), serde_json::to_vec(&manifest()).unwrap()).unwrap();

        // A zip imported by an older mclaunch as "1.0.0" is listed as 1.0.
        std::fs::create_dir_all(modloader_dir(&paths)).unwrap();
        zip_with(&modloader_dir(&paths).join("ModLoader-1.0.0.zip"), &[("ModLoader.class", b"..ModLoader 1.0.0..")]);
        let listed = imported(&paths);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].mc, "1.0");
        assert_eq!(imported_for(&paths, "1.0").len(), 1);
        assert_eq!(imported_for(&paths, "1.0.0").len(), 1);

        // Importing it now stores it under 1.0; the old copy no longer counts twice.
        let src = root.join("ModLoader 1.0.0.zip");
        zip_with(&src, &[("ModLoader.class", b"..ModLoader 1.0.0.."), ("aaa.class", b"patched")]);
        let info = import(&paths, &safe, &src).unwrap();
        assert_eq!(info.mc, "1.0");
        assert_eq!(info.file_name, "ModLoader-1.0.zip");
        let listed = imported(&paths);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].file_name, "ModLoader-1.0.zip");

        // b1.7.3 and 1.2.5 zips still import as before.
        let beta = root.join("ModLoader b1.7.3.zip");
        zip_with(&beta, &[("ModLoader.class", b"..ModLoader Beta 1.7.3..")]);
        assert_eq!(import(&paths, &safe, &beta).unwrap().mc, "b1.7.3");
        let r125 = root.join("ModLoader 1.2.5.zip");
        zip_with(&r125, &[("ModLoader.class", b"..ModLoader 1.2.5..")]);
        assert_eq!(import(&paths, &safe, &r125).unwrap().mc, "1.2.5");

        // A version that matches nothing: a clear message naming it.
        let odd = root.join("odd.zip");
        zip_with(&odd, &[("ModLoader.class", b"..ModLoader 1.9.9..")]);
        let e = import(&paths, &safe, &odd).unwrap_err().to_string();
        assert!(e.contains("\"1.9.9\"") && e.contains("Mojang's version list"), "{e}");

        // Installing with the old name builds the 1.0 version.
        std::fs::create_dir_all(paths.version_dir("1.0")).unwrap();
        zip_with(&paths.version_jar("1.0"), &[("aaa.class", b"vanilla")]);
        std::fs::write(
            paths.version_json("1.0"),
            r#"{"id":"1.0","type":"release","mainClass":"net.minecraft.client.Minecraft","downloads":{"client":{"sha1":"x","size":1,"url":"https://x/c.jar"}},"libraries":[]}"#,
        )
        .unwrap();
        let http = mclaunch_download::Http::new(true).unwrap();
        let l = Loaders::new(mclaunch_download::Installer::new(paths.clone(), safe.clone(), http, 2));
        assert_eq!(resolve_for_install(&l.installer, "1.0.0").await.unwrap(), "1.0");
        let progress: ProgressFn = std::sync::Arc::new(|_| {});
        assert_eq!(install(&l, "1.0.0", &progress).await.unwrap(), "1.0-ModLoader");
        assert_eq!(crate::read_zip_entry(&paths.version_jar("1.0-ModLoader"), "aaa.class").unwrap().unwrap(), b"patched");
    }

    /// Real files (network): `MCLAUNCH_IT_ROOT` = a launcher folder,
    /// `MCLAUNCH_IT_MODLOADER` = a ModLoader zip (e.g. "ModLoader 1.5.2.zip").
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn live_install_real_modloader() {
        let (Some(root), Some(zip)) = (std::env::var_os("MCLAUNCH_IT_ROOT"), std::env::var_os("MCLAUNCH_IT_MODLOADER")) else {
            return;
        };
        let root = std::fs::canonicalize(root).unwrap();
        let paths = LauncherPaths::new(root.clone());
        paths.ensure_layout().unwrap();
        let safe = SafePath::new(&root).unwrap();
        let info = import(&paths, &safe, Path::new(&zip)).unwrap();
        println!("imported ModLoader for {}", info.mc);
        let http = mclaunch_download::Http::new(false).unwrap();
        let l = Loaders::new(mclaunch_download::Installer::new(paths.clone(), safe.clone(), http, 8));
        let progress: ProgressFn = std::sync::Arc::new(|_| {});
        let installed = l
            .install_client(crate::Software::ModLoader, &info.mc, &info.mc, None, &progress)
            .await
            .unwrap();
        println!("installed {}", installed.version_id);
        // the launcher's own install/verify accepts the patched jar
        let report = l.installer.install(&installed.version_id, &progress).await.unwrap();
        println!("install: {} files", report.files);
        let v = l.installer.verify(&installed.version_id, &progress).await.unwrap();
        println!("verify: {}", v.summary());
        assert!(v.is_ok());
        let names = zip_entry_names(&paths.version_jar(&installed.version_id)).unwrap();
        assert!(names.contains(&"ModLoader.class".to_string()));
        assert!(!names.iter().any(|n| n.starts_with("META-INF")));
    }
}
