//! Create a modpack: choose the format (Modrinth `.mrpack`, CurseForge zip or
//! a plain game-folder zip), the Minecraft version and loader, the mods, and
//! optional extra folders (configs, resource packs, …), and write the file.
//!
//! Each format can only *link* to files of its own site: a `.mrpack` lists
//! Modrinth downloads and a CurseForge zip lists CurseForge files. Mods from
//! the other site (or jars from the computer) are embedded in the pack's
//! `overrides/mods/`. A plain zip embeds every jar.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use mclaunch_core::{LoaderKind, Progress, ProgressFn};
use serde_json::json;

use super::curseforge::cdn_url;
use crate::mods::{ModFile, ModRecord, Source, CF_SITE};
use crate::{io_err, modrinth, url_encode, LoaderError, Loaders, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CreateFormat {
    /// Modrinth `.mrpack`.
    Modrinth,
    /// CurseForge `manifest.json` zip.
    CurseForge,
    /// A zip of the game folder (`mods/`, `config/`, …).
    Zip,
}

impl CreateFormat {
    pub const ALL: [CreateFormat; 3] = [CreateFormat::Modrinth, CreateFormat::CurseForge, CreateFormat::Zip];

    pub fn label(self) -> &'static str {
        match self {
            CreateFormat::Modrinth => "Modrinth (.mrpack)",
            CreateFormat::CurseForge => "CurseForge (.zip)",
            CreateFormat::Zip => "Plain zip (.zip)",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            CreateFormat::Modrinth => "mrpack",
            _ => "zip",
        }
    }

    /// Which mods are linked (not embedded) in this format.
    pub fn links(self, source: Source) -> bool {
        matches!(
            (self, source),
            (CreateFormat::Modrinth, Source::Modrinth) | (CreateFormat::CurseForge, Source::CurseForge)
        )
    }
}

/// One mod in the pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackMod {
    pub title: String,
    pub source: Source,
    /// Modrinth project id or CurseForge project id.
    pub project_id: String,
    /// Modrinth version id or CurseForge file id.
    pub version_id: String,
    pub version: String,
    pub file_name: String,
    /// Where the jar can be downloaded (may be empty).
    pub urls: Vec<String>,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    /// The jar on this computer (an instance's `mods/`, or imported).
    pub local: Option<PathBuf>,
    /// Added because another mod needs it.
    pub dependency: bool,
}

impl PackMod {
    pub fn from_file(f: &ModFile, dependency: bool) -> Self {
        Self {
            title: if f.project.title.is_empty() { f.file_name.clone() } else { f.project.title.clone() },
            source: f.project.source,
            project_id: f.project.id.clone(),
            version_id: f.version_id.clone(),
            version: f.version.clone(),
            file_name: f.file_name.clone(),
            urls: f.urls.clone(),
            sha1: f.sha1.clone(),
            size: f.size,
            local: None,
            dependency,
        }
    }

    /// A mod already installed in an instance (with the launcher's record of
    /// where it came from, if any).
    pub fn from_installed(jar: &Path, title: &str, version: &str, record: Option<&ModRecord>) -> Self {
        let file_name = jar
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (source, project_id, version_id) = match record {
            Some(r) if r.source != Source::Local && !r.project_id.is_empty() && !r.version_id.is_empty() => {
                (r.source, r.project_id.clone(), r.version_id.clone())
            }
            _ => (Source::Local, String::new(), String::new()),
        };
        Self {
            title: title.to_string(),
            source,
            project_id,
            version_id,
            version: version.to_string(),
            file_name,
            urls: Vec::new(),
            sha1: None,
            size: std::fs::metadata(jar).ok().map(|m| m.len()),
            local: Some(jar.to_path_buf()),
            dependency: record.is_some_and(|r| r.dependency),
        }
    }

    /// Same project (or the same jar for local mods).
    pub fn same_as(&self, other: &PackMod) -> bool {
        if self.source == Source::Local || other.source == Source::Local {
            self.file_name.eq_ignore_ascii_case(&other.file_name)
        } else {
            self.source == other.source && self.project_id == other.project_id
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackSpec {
    pub format: CreateFormat,
    pub name: String,
    pub version: String,
    pub author: String,
    pub summary: String,
    pub mc: String,
    pub loader: LoaderKind,
    /// Loader version as the launcher stores it (`1.20.1-47.2.0`, `0.16.5`).
    pub loader_version: String,
    pub mods: Vec<PackMod>,
    /// Game folder to take extra files from (an instance folder).
    pub extras_from: Option<PathBuf>,
    /// Names of folders/files in `extras_from` to include (`config`,
    /// `resourcepacks`, `options.txt`, …).
    pub extras: Vec<String>,
}

/// Folders and files an instance can contribute to a pack.
pub const EXTRA_CHOICES: [&str; 6] = ["config", "resourcepacks", "shaderpacks", "kubejs", "defaultconfigs", "options.txt"];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreateReport {
    pub path: PathBuf,
    /// Mods referenced by download link / project id.
    pub linked: usize,
    /// Titles of mods whose jar is inside the pack.
    pub embedded: Vec<String>,
    /// Mods that could not be included, with the reason.
    pub skipped: Vec<String>,
}

/// `1.20.1-47.2.0` -> `47.2.0`; legacy `1.7.10-10.13.4.1614-1.7.10` ->
/// `10.13.4.1614`. Packs store the bare loader version.
pub fn bare_loader_version(mc: &str, v: &str) -> String {
    let v = v.trim();
    let v = v.strip_prefix(&format!("{mc}-")).unwrap_or(v);
    let v = v.strip_suffix(&format!("-{mc}")).unwrap_or(v);
    v.to_string()
}

/// `.mrpack` dependency key for a loader.
fn mrpack_loader_key(kind: LoaderKind) -> Option<&'static str> {
    Some(match kind {
        LoaderKind::Fabric => "fabric-loader",
        LoaderKind::Quilt => "quilt-loader",
        LoaderKind::Forge => "forge",
        LoaderKind::NeoForge => "neoforge",
        _ => return None,
    })
}

fn cf_loader_name(kind: LoaderKind) -> Option<&'static str> {
    Some(match kind {
        LoaderKind::Fabric => "fabric",
        LoaderKind::Quilt => "quilt",
        LoaderKind::Forge => "forge",
        LoaderKind::NeoForge => "neoforge",
        _ => return None,
    })
}

/// Check a spec before any download.
pub fn check(spec: &PackSpec) -> std::result::Result<(), String> {
    if spec.name.trim().is_empty() {
        return Err("Give the pack a name".into());
    }
    if spec.mc.trim().is_empty() {
        return Err("Choose a Minecraft version".into());
    }
    if mrpack_loader_key(spec.loader).is_none() {
        return Err("Choose a mod loader (Fabric, Quilt, Forge or NeoForge)".into());
    }
    if spec.loader_version.trim().is_empty() {
        return Err("The loader version is not known yet (it loads from the internet)".into());
    }
    if spec.mods.is_empty() {
        return Err("Add at least one mod".into());
    }
    let mut seen = HashSet::new();
    for m in &spec.mods {
        if !mclaunch_safety::is_plain_name(&m.file_name) {
            return Err(format!("{}: bad file name", m.title));
        }
        if !seen.insert(m.file_name.to_ascii_lowercase()) {
            return Err(format!("Two mods use the file name {}", m.file_name));
        }
    }
    Ok(())
}

/// Get a jar onto disk: the local copy, else a download into the cache.
async fn jar_path(l: &Loaders, m: &PackMod) -> Result<PathBuf> {
    if let Some(p) = m.local.as_ref().filter(|p| p.is_file()) {
        return Ok(p.clone());
    }
    let mut urls = m.urls.clone();
    match m.source {
        Source::Modrinth if urls.is_empty() && !m.version_id.is_empty() => {
            let v = modrinth::version(l, &m.version_id).await?;
            if let Some(f) = v.files.iter().find(|f| f.filename == m.file_name).or(v.primary_file()) {
                urls.push(f.url.clone());
            }
        }
        Source::CurseForge => {
            if let (Ok(p), Ok(f)) = (m.project_id.parse::<u64>(), m.version_id.parse::<u64>()) {
                urls.push(format!("{CF_SITE}/mods/{p}/files/{f}/download"));
                urls.push(cdn_url(f, &m.file_name));
            }
        }
        _ => {}
    }
    if urls.is_empty() {
        return Err(LoaderError::Failed(format!("{}: no download available", m.title)));
    }
    let src = match m.source {
        Source::Modrinth => "modrinth",
        Source::CurseForge => "curseforge",
        Source::Local => "local",
    };
    let dest = l
        .cache_dir("packs")
        .join(src)
        .join(url_encode(if m.version_id.is_empty() { "local" } else { &m.version_id }))
        .join(&m.file_name);
    let mut last = None;
    for u in urls {
        match l.fetch_file(&u, &dest, m.sha1.clone()).await {
            Ok(()) => return Ok(dest),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| LoaderError::Failed("download failed".into())))
}

enum Entry {
    /// Bytes at a path inside the zip.
    Bytes(String, Vec<u8>),
    /// A file on disk copied to a path inside the zip.
    File(String, PathBuf),
}

/// Build the pack and write it to `out` (replaced if it exists).
pub async fn create(
    l: &Loaders,
    spec: &PackSpec,
    out: &Path,
    progress: &ProgressFn,
) -> Result<CreateReport> {
    check(spec).map_err(LoaderError::Failed)?;
    let fmt = spec.format;
    let mods_dir = if fmt == CreateFormat::Zip { "mods" } else { "overrides/mods" };
    let mut report = CreateReport { path: out.to_path_buf(), ..Default::default() };
    let mut entries: Vec<Entry> = Vec::new();
    let mut mr_files = Vec::new();
    let mut cf_files = Vec::new();
    let total = spec.mods.len() as u64;

    for (i, m) in spec.mods.iter().enumerate() {
        progress(Progress {
            stage: format!("Adding {}", m.title),
            done: i as u64,
            total,
            ..Default::default()
        });
        if fmt.links(m.source) {
            match m.source {
                Source::Modrinth => {
                    let v = modrinth::version(l, &m.version_id).await?;
                    let f = v
                        .files
                        .iter()
                        .find(|f| f.filename == m.file_name)
                        .or(v.primary_file())
                        .ok_or_else(|| LoaderError::Failed(format!("{}: the version has no file", m.title)))?;
                    let mut hashes = serde_json::Map::new();
                    if let Some(h) = &f.hashes.sha1 {
                        hashes.insert("sha1".into(), json!(h));
                    }
                    if let Some(h) = &f.hashes.sha512 {
                        hashes.insert("sha512".into(), json!(h));
                    }
                    if !hashes.contains_key("sha512") || !hashes.contains_key("sha1") {
                        return Err(LoaderError::Failed(format!("{}: Modrinth gave no checksums", m.title)));
                    }
                    mr_files.push(json!({
                        "path": format!("mods/{}", f.filename),
                        "hashes": hashes,
                        "env": {"client": "required", "server": "required"},
                        "downloads": [f.url],
                        "fileSize": f.size.unwrap_or(0),
                    }));
                }
                Source::CurseForge => {
                    let (Ok(p), Ok(f)) = (m.project_id.parse::<u64>(), m.version_id.parse::<u64>()) else {
                        report.skipped.push(format!("{}: missing CurseForge ids", m.title));
                        continue;
                    };
                    cf_files.push(json!({"projectID": p, "fileID": f, "required": true}));
                }
                Source::Local => unreachable!("local mods are never linked"),
            }
            report.linked += 1;
            continue;
        }
        match jar_path(l, m).await {
            Ok(path) => {
                entries.push(Entry::File(format!("{mods_dir}/{}", m.file_name), path));
                report.embedded.push(m.title.clone());
            }
            Err(e) => report.skipped.push(format!("{}: {e}", m.title)),
        }
    }

    // metadata
    let loader_v = bare_loader_version(&spec.mc, &spec.loader_version);
    match fmt {
        CreateFormat::Modrinth => {
            let mut deps = serde_json::Map::new();
            deps.insert("minecraft".into(), json!(spec.mc));
            deps.insert(mrpack_loader_key(spec.loader).expect("checked").into(), json!(loader_v));
            let mut index = json!({
                "formatVersion": 1,
                "game": "minecraft",
                "versionId": spec.version,
                "name": spec.name,
                "files": mr_files,
                "dependencies": deps,
            });
            if !spec.summary.trim().is_empty() {
                index["summary"] = json!(spec.summary);
            }
            entries.push(Entry::Bytes(
                "modrinth.index.json".into(),
                serde_json::to_vec_pretty(&index).expect("json"),
            ));
        }
        CreateFormat::CurseForge => {
            let manifest = json!({
                "minecraft": {
                    "version": spec.mc,
                    "modLoaders": [{"id": format!("{}-{loader_v}", cf_loader_name(spec.loader).expect("checked")), "primary": true}],
                },
                "manifestType": "minecraftModpack",
                "manifestVersion": 1,
                "name": spec.name,
                "version": spec.version,
                "author": spec.author,
                "files": cf_files,
                "overrides": "overrides",
            });
            entries.push(Entry::Bytes("manifest.json".into(), serde_json::to_vec_pretty(&manifest).expect("json")));
            let mut list = String::from("<ul>\n");
            for m in spec.mods.iter() {
                let t = m.title.replace('&', "&amp;").replace('<', "&lt;");
                list.push_str(&format!("<li>{t}</li>\n"));
            }
            list.push_str("</ul>\n");
            entries.push(Entry::Bytes("modlist.html".into(), list.into_bytes()));
        }
        CreateFormat::Zip => {}
    }

    // extra folders and files from the instance
    let prefix = if fmt == CreateFormat::Zip { "" } else { "overrides/" };
    if let Some(root) = &spec.extras_from {
        for name in &spec.extras {
            if !EXTRA_CHOICES.contains(&name.as_str()) {
                continue;
            }
            let p = root.join(name);
            if p.is_file() {
                entries.push(Entry::File(format!("{prefix}{name}"), p));
            } else if p.is_dir() {
                collect_dir(&p, &format!("{prefix}{name}"), &mut entries);
            }
        }
    }

    progress(Progress::stage("Writing the pack"));
    let out2 = out.to_path_buf();
    tokio::task::spawn_blocking(move || write_zip(&out2, entries))
        .await
        .map_err(|e| LoaderError::Failed(format!("writing the pack crashed: {e}")))??;
    Ok(report)
}

/// Every file below `dir`, skipping hidden files and anything huge.
fn collect_dir(dir: &Path, zip_prefix: &str, out: &mut Vec<Entry>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for e in items {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            collect_dir(&path, &format!("{zip_prefix}/{name}"), out);
        } else if ft.is_file() && e.metadata().is_ok_and(|m| m.len() <= 512 * 1024 * 1024) {
            out.push(Entry::File(format!("{zip_prefix}/{name}"), path));
        }
    }
}

fn write_zip(out: &Path, entries: Vec<Entry>) -> Result<()> {
    let tmp = out.with_extension("part");
    let file = std::fs::File::create(&tmp).map_err(io_err(&tmp))?;
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let deflate = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let stored = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .large_file(true);
    let zerr = |e: zip::result::ZipError| LoaderError::Failed(format!("writing the pack: {e}"));
    let mut seen = HashSet::new();
    let result = (|| -> Result<()> {
        for e in entries {
            let name = match &e {
                Entry::Bytes(n, _) | Entry::File(n, _) => n.clone(),
            };
            if !seen.insert(name.clone()) {
                continue;
            }
            let opts = if name.ends_with(".jar") || name.ends_with(".zip") { stored } else { deflate };
            z.start_file(name.as_str(), opts).map_err(zerr)?;
            match e {
                Entry::Bytes(_, b) => z.write_all(&b).map_err(io_err(out))?,
                Entry::File(_, p) => {
                    let mut f = std::fs::File::open(&p).map_err(io_err(&p))?;
                    std::io::copy(&mut f, &mut z).map_err(io_err(&p))?;
                }
            }
        }
        z.finish().map_err(zerr)?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, out).map_err(io_err(out))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::ProjectRef;

    fn jar(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"{"schemaVersion":1,"id":"testmod","version":"1.0"}"#).unwrap();
        z.finish().unwrap();
        p
    }

    fn loaders(dir: &Path) -> Loaders {
        let paths = mclaunch_core::LauncherPaths::new(dir.to_path_buf());
        let safe = mclaunch_safety::SafePath::new(dir).unwrap();
        let http = mclaunch_download::Http::new(true).unwrap();
        Loaders::new(mclaunch_download::Installer::new(paths, safe, http, 2))
    }

    fn spec(format: CreateFormat, mods: Vec<PackMod>) -> PackSpec {
        PackSpec {
            format,
            name: "Test Pack".into(),
            version: "1.0.0".into(),
            author: "Me".into(),
            summary: "A test".into(),
            mc: "1.20.1".into(),
            loader: LoaderKind::Forge,
            loader_version: "1.20.1-47.2.0".into(),
            mods,
            extras_from: None,
            extras: vec![],
        }
    }

    #[test]
    fn loader_versions() {
        assert_eq!(bare_loader_version("1.20.1", "1.20.1-47.2.0"), "47.2.0");
        assert_eq!(bare_loader_version("1.7.10", "1.7.10-10.13.4.1614-1.7.10"), "10.13.4.1614");
        assert_eq!(bare_loader_version("1.21.1", "0.16.5"), "0.16.5");
    }

    #[test]
    fn checks() {
        let d = tempfile::tempdir().unwrap();
        let j = jar(d.path(), "a.jar");
        let m = PackMod::from_installed(&j, "A", "1.0", None);
        assert!(check(&spec(CreateFormat::Zip, vec![])).is_err());
        assert!(check(&spec(CreateFormat::Zip, vec![m.clone()])).is_ok());
        assert!(check(&spec(CreateFormat::Zip, vec![m.clone(), m.clone()])).unwrap_err().contains("Two mods"));
        let mut s = spec(CreateFormat::Zip, vec![m]);
        s.loader = LoaderKind::Vanilla;
        assert!(check(&s).is_err());
        assert!(CreateFormat::Modrinth.links(Source::Modrinth));
        assert!(!CreateFormat::Modrinth.links(Source::CurseForge));
        assert!(!CreateFormat::Zip.links(Source::Modrinth));
    }

    /// Packs made here are read back by the launcher's own modpack reader.
    #[tokio::test]
    async fn round_trip_each_format() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let l = loaders(&root);
        let inst = root.join("instances/src");
        std::fs::create_dir_all(inst.join("mods")).unwrap();
        std::fs::create_dir_all(inst.join("config")).unwrap();
        std::fs::write(inst.join("config/a.toml"), "x = 1").unwrap();
        std::fs::write(inst.join("options.txt"), "fov:0.5").unwrap();
        let local = PackMod::from_installed(&jar(&inst.join("mods"), "local.jar"), "Local", "1.0", None);
        // a CurseForge mod that is linked in CF packs (no download needed)
        let cf = PackMod {
            title: "JEI".into(),
            source: Source::CurseForge,
            project_id: "238222".into(),
            version_id: "4712868".into(),
            version: "15.2".into(),
            file_name: "jei.jar".into(),
            urls: vec![],
            sha1: None,
            size: None,
            local: Some(jar(&inst.join("mods"), "jei.jar")),
            dependency: false,
        };
        let progress: ProgressFn = std::sync::Arc::new(|_| {});
        for fmt in CreateFormat::ALL {
            let mut s = spec(fmt, vec![local.clone(), cf.clone()]);
            s.extras_from = Some(inst.clone());
            s.extras = vec!["config".into(), "options.txt".into(), "../../etc".into()];
            let out = root.join(format!("pack.{}", fmt.extension()));
            let rep = create(&l, &s, &out, &progress).await.unwrap();
            let names = crate::zip_entry_names(&out).unwrap();
            let info = super::super::read_pack(&out, None).unwrap();
            if fmt != CreateFormat::Zip {
                // a plain zip has no metadata; the importer guesses from the mods
                assert_eq!(info.mc_version.as_deref(), Some("1.20.1"), "{fmt:?}");
            }
            match fmt {
                CreateFormat::CurseForge => {
                    assert_eq!(rep.linked, 1);
                    assert_eq!(rep.embedded, ["Local"]);
                    assert_eq!(info.format, super::super::PackFormat::CurseForge);
                    assert_eq!(info.loader, LoaderKind::Forge);
                    assert_eq!(info.loader_version.as_deref(), Some("47.2.0"));
                    assert_eq!(info.curseforge.len(), 1);
                    assert!(names.contains(&"overrides/mods/local.jar".to_string()));
                    assert!(names.contains(&"overrides/config/a.toml".to_string()));
                    assert!(names.contains(&"modlist.html".to_string()));
                }
                CreateFormat::Modrinth => {
                    assert_eq!(rep.linked, 0);
                    assert_eq!(rep.embedded.len(), 2);
                    assert_eq!(info.format, super::super::PackFormat::Modrinth);
                    assert_eq!(info.loader_version.as_deref(), Some("47.2.0"));
                    assert!(names.contains(&"overrides/mods/jei.jar".to_string()));
                    assert!(names.contains(&"overrides/options.txt".to_string()));
                }
                CreateFormat::Zip => {
                    assert_eq!(rep.embedded.len(), 2);
                    assert!(names.contains(&"mods/local.jar".to_string()));
                    assert!(names.contains(&"config/a.toml".to_string()));
                    assert!(!names.iter().any(|n| n.contains("etc")));
                    assert_eq!(super::super::sniff(&out), Some(super::super::PackFormat::Generic));
                }
            }
        }
        // from a ModFile
        let f = ModFile {
            project: ProjectRef { source: Source::Modrinth, id: "AANobbMI".into(), title: "Sodium".into() },
            version_id: "v".into(),
            version: "0.5".into(),
            file_name: "sodium.jar".into(),
            urls: vec!["https://cdn.modrinth.com/x".into()],
            sha1: None,
            size: Some(1),
            deps: vec![],
            page: String::new(),
        };
        let pm = PackMod::from_file(&f, true);
        assert!(pm.dependency && pm.same_as(&pm.clone()));
    }

    /// Real Modrinth mod linked in a .mrpack (network).
    #[tokio::test]
    #[ignore]
    async fn live_mrpack_links_modrinth() {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        let paths = mclaunch_core::LauncherPaths::new(root.clone());
        let safe = mclaunch_safety::SafePath::new(&root).unwrap();
        let l = Loaders::new(mclaunch_download::Installer::new(paths, safe, mclaunch_download::Http::new(false).unwrap(), 2));
        let t = crate::mods::Target { dir: root.clone(), loader: LoaderKind::Fabric, mc: "1.20.1".into() };
        let sodium = ProjectRef { source: Source::Modrinth, id: "AANobbMI".into(), title: "Sodium".into() };
        let f = crate::mods::resolve(&l, None, &sodium, &t).await.unwrap().unwrap();
        let mut s = spec(CreateFormat::Modrinth, vec![PackMod::from_file(&f, false)]);
        s.loader = LoaderKind::Fabric;
        s.loader_version = "0.16.5".into();
        let out = root.join("p.mrpack");
        let progress: ProgressFn = std::sync::Arc::new(|_| {});
        let rep = create(&l, &s, &out, &progress).await.unwrap();
        assert_eq!(rep.linked, 1);
        let info = super::super::read_pack(&out, None).unwrap();
        assert_eq!(info.files.len(), 1);
        assert!(info.files[0].sha512.is_some());
        println!("{:?}", info.files[0]);
    }
}
