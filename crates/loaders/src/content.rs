//! Browse and install content other than mods: resource packs, data packs,
//! shader packs, modpacks and server plugins. Everything comes from
//! Modrinth or CurseForge, or is imported from the computer.
//!
//! The target folders (`resourcepacks/`, `shaderpacks/`, `saves/<world>/
//! datapacks/`, `plugins/`) are user data: files are only ever added there
//! (never replaced), and removing one moves it to the recycle bin.

use std::path::{Path, PathBuf};

use mclaunch_core::{Progress, ProgressFn};
use mclaunch_safety::{SafePath, SafetyError};
use serde::Deserialize;

use crate::mods::{
    cf_file, cf_get, CfData, CfFile, CfMod, ModFile, MrSearch, ProjectRef, SearchHit, Source,
    CF_API, CF_SITE,
};
use crate::modpack::curseforge::cdn_url;
use crate::{modrinth, url_encode, zip_entry_names, LoaderError, Loaders, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContentKind {
    ResourcePack,
    DataPack,
    ShaderPack,
    Modpack,
    Plugin,
}

impl ContentKind {
    pub const ALL: [ContentKind; 5] = [
        ContentKind::ResourcePack,
        ContentKind::DataPack,
        ContentKind::ShaderPack,
        ContentKind::Modpack,
        ContentKind::Plugin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ContentKind::ResourcePack => "Resource packs",
            ContentKind::DataPack => "Data packs",
            ContentKind::ShaderPack => "Shader packs",
            ContentKind::Modpack => "Modpacks",
            ContentKind::Plugin => "Plugins",
        }
    }

    pub fn singular(self) -> &'static str {
        match self {
            ContentKind::ResourcePack => "resource pack",
            ContentKind::DataPack => "data pack",
            ContentKind::ShaderPack => "shader pack",
            ContentKind::Modpack => "modpack",
            ContentKind::Plugin => "plugin",
        }
    }

    /// Modrinth `project_type`.
    pub fn modrinth_type(self) -> &'static str {
        match self {
            ContentKind::ResourcePack => "resourcepack",
            ContentKind::DataPack => "datapack",
            ContentKind::ShaderPack => "shader",
            ContentKind::Modpack => "modpack",
            ContentKind::Plugin => "plugin",
        }
    }

    /// CurseForge class id (game 432 = Minecraft).
    pub fn curseforge_class(self) -> u32 {
        match self {
            ContentKind::ResourcePack => 12,
            ContentKind::DataPack => 6945,
            ContentKind::ShaderPack => 6552,
            ContentKind::Modpack => 4471,
            ContentKind::Plugin => 5,
        }
    }

    /// File extensions accepted from the computer.
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            ContentKind::Plugin => &["jar"],
            ContentKind::Modpack => &["mrpack", "zip"],
            _ => &["zip"],
        }
    }
}

/// Which versions fit the target.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentFilter {
    /// Minecraft version, e.g. `1.20.1`.
    pub mc: Option<String>,
    /// Acceptable Modrinth loader names (`paper`, `iris`, `datapack`, …).
    /// Empty accepts anything.
    pub loaders: Vec<String>,
}

/// One published version of a project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentVersion {
    pub file: ModFile,
    pub game_versions: Vec<String>,
    /// Lowercase loader names (Modrinth), or loader tags (CurseForge).
    pub loaders: Vec<String>,
    pub release: bool,
}

/// `1.20` published on a plugin matches a `1.20.4` server.
fn mc_matches(published: &str, mc: &str) -> bool {
    published == mc || mc.strip_prefix(published).is_some_and(|rest| rest.starts_with('.'))
}

impl ContentVersion {
    pub fn fits(&self, f: &ContentFilter) -> bool {
        let mc_ok = match &f.mc {
            Some(mc) => self.game_versions.iter().any(|g| mc_matches(g, mc)),
            None => true,
        };
        let loader_ok = f.loaders.is_empty()
            || self.loaders.is_empty()
            || self
                .loaders
                .iter()
                .any(|l| f.loaders.iter().any(|w| w.eq_ignore_ascii_case(l)));
        mc_ok && loader_ok
    }
}

/// Newest release that fits, else the newest fitting version.
pub fn pick_best<'a>(versions: &'a [ContentVersion], f: &ContentFilter) -> Option<&'a ContentVersion> {
    let fitting = || versions.iter().filter(|v| v.fits(f));
    fitting().find(|v| v.release).or_else(|| fitting().next())
}

fn page_url(kind: ContentKind, source: Source, slug_or_id: &str) -> String {
    match source {
        Source::Modrinth => format!("https://modrinth.com/{}/{slug_or_id}", kind.modrinth_type()),
        _ => format!("https://www.curseforge.com/projects/{slug_or_id}"),
    }
}

// ------------------------------------------------------------- search

/// Search Modrinth or CurseForge (CurseForge search needs an API key; without
/// one, install by project ID).
pub async fn search(
    l: &Loaders,
    curseforge_key: Option<&str>,
    source: Source,
    kind: ContentKind,
    query: &str,
    filter: &ContentFilter,
) -> Result<Vec<SearchHit>> {
    match source {
        Source::Modrinth => {
            let mut facets: Vec<Vec<String>> =
                vec![vec![format!("project_type:{}", kind.modrinth_type())]];
            if !filter.loaders.is_empty() {
                facets.push(filter.loaders.iter().map(|n| format!("categories:{n}")).collect());
            }
            if let Some(mc) = &filter.mc {
                facets.push(vec![format!("versions:{mc}")]);
            }
            let facets = serde_json::to_string(&facets).unwrap_or_default();
            let index = if query.trim().is_empty() { "downloads" } else { "relevance" };
            let url = format!(
                "{}/search?query={}&limit=40&index={index}&facets={}",
                modrinth::API,
                url_encode(query.trim()),
                url_encode(&facets)
            );
            let res: MrSearch = l.http().get_json(&url).await?;
            Ok(res
                .hits
                .into_iter()
                .map(|h| SearchHit {
                    page: page_url(kind, Source::Modrinth, if h.slug.is_empty() { &h.project_id } else { &h.slug }),
                    project: ProjectRef {
                        source: Source::Modrinth,
                        id: h.project_id,
                        title: h.title,
                    },
                    author: h.author,
                    description: h.description,
                    downloads: h.downloads,
                })
                .collect())
        }
        Source::CurseForge => {
            let key = curseforge_key.filter(|k| !k.trim().is_empty()).ok_or_else(|| {
                LoaderError::Unsupported(
                    "CurseForge search needs an API key (Settings → Network). Without one, install by project ID.".into(),
                )
            })?;
            let mut url = format!(
                "{CF_API}/mods/search?gameId=432&classId={}&sortField=2&sortOrder=desc&pageSize=40&searchFilter={}",
                kind.curseforge_class(),
                url_encode(query.trim())
            );
            if let Some(mc) = &filter.mc {
                url.push_str(&format!("&gameVersion={}", url_encode(mc)));
            }
            let res: CfData<Vec<CfMod>> = cf_get(l, key, &url).await?;
            Ok(res
                .data
                .into_iter()
                .map(|m| SearchHit {
                    page: m
                        .links
                        .as_ref()
                        .and_then(|x| x.website_url.clone())
                        .unwrap_or_else(|| page_url(kind, Source::CurseForge, &m.id.to_string())),
                    author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
                    description: m.summary,
                    downloads: m.download_count as u64,
                    project: ProjectRef {
                        source: Source::CurseForge,
                        id: m.id.to_string(),
                        title: m.name,
                    },
                })
                .collect())
        }
        Source::Local => Ok(Vec::new()),
    }
}

// ----------------------------------------------------------- versions

#[derive(Deserialize)]
struct CfFileExtra {
    #[serde(default, rename = "isServerPack")]
    is_server_pack: bool,
}

/// Every version of a project, newest first.
pub async fn list_versions(
    l: &Loaders,
    curseforge_key: Option<&str>,
    kind: ContentKind,
    project: &ProjectRef,
) -> Result<Vec<ContentVersion>> {
    match project.source {
        Source::Modrinth => {
            let url = format!("{}/project/{}/version", modrinth::API, project.id);
            let cache = l
                .cache_dir("modrinth")
                .join(format!("all-versions-{}.json", url_encode(&project.id)));
            let (versions, _): (Vec<modrinth::MrVersion>, bool) = l.cached_json(&url, &cache).await?;
            let title = if project.title.is_empty() {
                modrinth::project(l, &project.id).await.map(|p| p.title).unwrap_or_default()
            } else {
                project.title.clone()
            };
            Ok(versions
                .into_iter()
                .filter_map(|v| {
                    let file = v.primary_file()?.clone();
                    if !mclaunch_safety::is_plain_name(&file.filename) {
                        return None;
                    }
                    Some(ContentVersion {
                        release: v.version_type == "release",
                        game_versions: v.game_versions.clone(),
                        loaders: v.loaders.iter().map(|s| s.to_ascii_lowercase()).collect(),
                        file: ModFile {
                            project: ProjectRef {
                                source: Source::Modrinth,
                                id: v.project_id.clone(),
                                title: title.clone(),
                            },
                            version_id: v.id.clone(),
                            version: v.version_number.clone(),
                            file_name: file.filename.clone(),
                            urls: vec![file.url.clone()],
                            sha1: file.hashes.sha1.clone(),
                            size: file.size,
                            deps: Vec::new(),
                            page: page_url(kind, Source::Modrinth, &v.project_id),
                        },
                    })
                })
                .collect())
        }
        Source::CurseForge => {
            let id: u64 = project.id.trim().parse().map_err(|_| {
                LoaderError::Failed(format!("\"{}\" is not a CurseForge project ID", project.id))
            })?;
            let key = curseforge_key.filter(|k| !k.trim().is_empty());
            let mut raw: Vec<serde_json::Value> = Vec::new();
            for page in 0..6u32 {
                let batch: Vec<serde_json::Value> = match key {
                    Some(k) => {
                        cf_get::<CfData<Vec<serde_json::Value>>>(
                            l,
                            k,
                            &format!("{CF_API}/mods/{id}/files?pageSize=50&index={}", page * 50),
                        )
                        .await?
                        .data
                    }
                    None => {
                        l.http()
                            .get_json::<CfData<Vec<serde_json::Value>>>(&format!(
                                "{CF_SITE}/mods/{id}/files?pageIndex={page}&pageSize=50"
                            ))
                            .await?
                            .data
                    }
                };
                let last = batch.len() < 50;
                raw.extend(batch);
                if last {
                    break;
                }
            }
            let title = if project.title.is_empty() {
                match key {
                    Some(k) => cf_get::<CfData<CfMod>>(l, k, &format!("{CF_API}/mods/{id}"))
                        .await
                        .map(|d| d.data.name)
                        .unwrap_or_default(),
                    None => String::new(),
                }
            } else {
                project.title.clone()
            };
            let page = page_url(kind, Source::CurseForge, &id.to_string());
            let mut out = Vec::new();
            for v in raw {
                let extra: CfFileExtra = serde_json::from_value(v.clone()).unwrap_or(CfFileExtra { is_server_pack: false });
                if extra.is_server_pack {
                    continue;
                }
                let Ok(f) = serde_json::from_value::<CfFile>(v) else { continue };
                let game_versions: Vec<String> = f
                    .game_versions
                    .iter()
                    .filter(|g| g.split('.').count() >= 2 && g.starts_with(|c: char| c.is_ascii_digit()))
                    .cloned()
                    .collect();
                let loaders: Vec<String> = f
                    .game_versions
                    .iter()
                    .filter(|g| !g.starts_with(|c: char| c.is_ascii_digit()))
                    .map(|g| g.to_ascii_lowercase())
                    .filter(|g| !matches!(g.as_str(), "client" | "server" | "java"))
                    .collect();
                let release = f.release_type == 1;
                let file_id = f.id;
                let t = if title.is_empty() { f.display_name.clone() } else { title.clone() };
                let Ok(Some(mut file)) = cf_file(id, t, f, page.clone(), |_| Vec::new()) else {
                    continue;
                };
                if key.is_none() {
                    file.urls = vec![
                        format!("{CF_SITE}/mods/{id}/files/{file_id}/download"),
                        cdn_url(file_id, &file.file_name),
                    ];
                }
                // CurseForge's loader tags (e.g. "Bukkit") don't match
                // Modrinth names; don't filter on them.
                let loaders = if kind == ContentKind::Modpack { loaders } else { Vec::new() };
                out.push(ContentVersion { file, game_versions, loaders, release });
            }
            Ok(out)
        }
        Source::Local => Ok(Vec::new()),
    }
}

// ------------------------------------------------------------ install

impl ContentKind {
    /// Folder name inside `Cached-Downloads/`.
    pub fn cache_category(self) -> &'static str {
        match self {
            ContentKind::ResourcePack => "resourcepack",
            ContentKind::DataPack => "datapack",
            ContentKind::ShaderPack => "shaderpack",
            ContentKind::Modpack => "modpack",
            ContentKind::Plugin => "plugin",
        }
    }
}

/// `Cached-Downloads/<category>/<minecraft>[/<loader>]/<file>`: modpacks and
/// plugins are also sorted by loader (`fabric`, `paper`, …).
pub fn cache_path(l: &Loaders, kind: ContentKind, v: &ContentVersion, filter: &ContentFilter) -> PathBuf {
    let mc = filter
        .mc
        .clone()
        .or_else(|| v.game_versions.first().cloned())
        .unwrap_or_else(|| "any".into());
    let loader = match kind {
        ContentKind::Modpack | ContentKind::Plugin => Some(
            v.loaders
                .iter()
                .find(|l| filter.loaders.iter().any(|w| w.eq_ignore_ascii_case(l)))
                .or(v.loaders.first())
                .cloned()
                .unwrap_or_else(|| "any".into()),
        ),
        _ => None,
    };
    l.cached_download(kind.cache_category(), &mc, loader.as_deref(), &v.file.file_name)
}

/// Download a version's file into `Cached-Downloads/` and return its path.
/// A file already there (with the right checksum/size) is used as it is,
/// so the same version is never downloaded twice. Progress is reported in
/// bytes.
pub async fn download(
    l: &Loaders,
    kind: ContentKind,
    v: &ContentVersion,
    filter: &ContentFilter,
    progress: &ProgressFn,
) -> Result<PathBuf> {
    let f = &v.file;
    let dest = cache_path(l, kind, v, filter);
    let cached_ok = dest.is_file()
        && (f.sha1.is_some() || f.size.is_some())
        && mclaunch_download::hash::file_matches(&dest, f.size, f.sha1.as_deref());
    if cached_ok {
        progress(Progress::stage(format!("{} is already downloaded", f.file_name)));
        return Ok(dest);
    }
    if f.urls.is_empty() {
        return Err(LoaderError::Failed(format!(
            "The author of {} does not allow downloads from other apps. Download it from {} and use Import.",
            f.project.title, f.page
        )));
    }
    let mut task = mclaunch_download::DownloadTask::new(f.urls[0].clone(), &dest)
        .sha1(f.sha1.clone())
        .size(f.size);
    for m in f.urls.iter().skip(1) {
        task = task.mirror(m.clone());
    }
    let summary = mclaunch_download::Downloader::new(l.http().clone(), l.safe().clone(), 1)
        .run(vec![task], &format!("Downloading {}", f.file_name), progress)
        .await;
    if !summary.is_ok() {
        return Err(LoaderError::Failed(summary.failure_text()));
    }
    Ok(dest)
}


#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    Added(PathBuf),
    /// A file with that name is already there (nothing was replaced).
    AlreadyThere(PathBuf),
}

/// Copy a file into a target folder without replacing anything.
pub fn add_file(safe: &SafePath, file: &Path, dest_dir: &Path, name: &str) -> Result<Added> {
    if !mclaunch_safety::is_plain_name(name) {
        return Err(LoaderError::Failed(format!("bad file name {name}")));
    }
    safe.create_dir_all(dest_dir)?;
    let dest = dest_dir.join(name);
    match safe.copy_new(file, &dest) {
        Ok(_) => Ok(Added::Added(dest)),
        Err(SafetyError::AlreadyExists(_)) => Ok(Added::AlreadyThere(dest)),
        Err(e) => Err(e.into()),
    }
}

/// Check that a file from the computer is the right kind of content.
pub fn validate(kind: ContentKind, path: &Path) -> std::result::Result<(), String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !kind.extensions().iter().any(|e| name.ends_with(&format!(".{e}"))) {
        return Err(format!(
            "not a {} file (expected .{})",
            kind.singular(),
            kind.extensions().join(" / .")
        ));
    }
    let entries = zip_entry_names(path).map_err(|e| format!("cannot read it: {e}"))?;
    let has = |p: &dyn Fn(&str) -> bool| entries.iter().any(|e| p(e));
    let ok = match kind {
        // pack.mcmeta (1.6+) or pack.txt (old texture packs)
        ContentKind::ResourcePack => has(&|e| e == "pack.mcmeta" || e == "pack.txt"),
        ContentKind::DataPack => has(&|e| e == "pack.mcmeta") && has(&|e| e.starts_with("data/")),
        ContentKind::ShaderPack => has(&|e| e.starts_with("shaders/") || e.split('/').nth(1) == Some("shaders")),
        ContentKind::Plugin => has(&|e| e == "plugin.yml" || e == "paper-plugin.yml"),
        ContentKind::Modpack => crate::modpack::sniff(path).is_some(),
    };
    if ok {
        return Ok(());
    }
    let wrapped = match kind {
        ContentKind::ResourcePack | ContentKind::DataPack => has(&|e| e.ends_with("/pack.mcmeta")),
        _ => false,
    };
    Err(if wrapped {
        format!("pack.mcmeta is inside a folder in the zip; re-zip the folder's contents so it works as a {}", kind.singular())
    } else {
        match kind {
            ContentKind::ResourcePack => "no pack.mcmeta inside: not a resource pack".into(),
            ContentKind::DataPack => "no pack.mcmeta and data/ folder inside: not a data pack".into(),
            ContentKind::ShaderPack => "no shaders/ folder inside: not a shader pack".into(),
            ContentKind::Plugin => "no plugin.yml inside: not a Bukkit/Spigot/Paper plugin".into(),
            ContentKind::Modpack => "not a Modrinth, CurseForge, MultiMC or game-folder modpack".into(),
        }
    })
}

/// A file or folder in a target folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalItem {
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
}

/// What is installed in `dir` for this kind of content.
pub fn list_installed(kind: ContentKind, dir: &Path) -> Vec<LocalItem> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<LocalItem> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let meta = e.metadata().ok()?;
            let lower = name.to_lowercase();
            let wanted = if meta.is_dir() {
                kind != ContentKind::Plugin && !name.starts_with('.')
            } else {
                match kind {
                    ContentKind::Plugin => lower.ends_with(".jar"),
                    _ => lower.ends_with(".zip"),
                }
            };
            wanted.then(|| LocalItem {
                name,
                size: if meta.is_dir() { 0 } else { meta.len() },
                is_dir: meta.is_dir(),
            })
        })
        .collect();
    out.sort_by_key(|i| i.name.to_lowercase());
    out
}

/// Loader names a kind always needs (data packs: only real data pack files,
/// not the mod or plugin builds some projects also publish).
pub fn kind_loaders(kind: ContentKind) -> Vec<String> {
    match kind {
        ContentKind::DataPack => vec!["datapack".into()],
        _ => Vec::new(),
    }
}

/// Modrinth loader names a server can run plugins for.
pub fn plugin_loaders(server_kind: &str) -> Vec<String> {
    let v: &[&str] = match server_kind.to_ascii_lowercase().as_str() {
        "paper" => &["paper", "spigot", "bukkit"],
        "purpur" => &["purpur", "paper", "spigot", "bukkit"],
        "folia" => &["folia"],
        "spigot" => &["spigot", "bukkit"],
        _ => &[],
    };
    v.iter().map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn ver(gv: &[&str], loaders: &[&str], release: bool, id: &str) -> ContentVersion {
        ContentVersion {
            file: ModFile {
                project: ProjectRef { source: Source::Modrinth, id: "p".into(), title: "P".into() },
                version_id: id.into(),
                version: id.into(),
                file_name: format!("{id}.zip"),
                urls: vec![],
                sha1: None,
                size: None,
                deps: vec![],
                page: String::new(),
            },
            game_versions: gv.iter().map(|s| s.to_string()).collect(),
            loaders: loaders.iter().map(|s| s.to_string()).collect(),
            release,
        }
    }

    #[test]
    fn filtering_and_best() {
        let vs = vec![
            ver(&["1.21"], &["paper"], false, "beta"),
            ver(&["1.20"], &["paper"], true, "old"),
            ver(&["1.21", "1.21.1"], &["folia"], true, "folia"),
            ver(&["1.21"], &["paper", "spigot"], true, "rel"),
        ];
        let f = ContentFilter { mc: Some("1.21.1".into()), loaders: plugin_loaders("paper") };
        assert_eq!(pick_best(&vs, &f).unwrap().file.version_id, "rel");
        let folia = ContentFilter { mc: Some("1.21.1".into()), loaders: plugin_loaders("folia") };
        assert_eq!(pick_best(&vs, &folia).unwrap().file.version_id, "folia");
        let none = ContentFilter { mc: Some("1.19".into()), loaders: vec![] };
        assert!(pick_best(&vs, &none).is_none());
        assert!(mc_matches("1.20", "1.20.4"));
        assert!(!mc_matches("1.2", "1.20.4"));
    }

    fn zip(dir: &Path, name: &str, entries: &[&str]) -> PathBuf {
        let p = dir.join(name);
        let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        for e in entries {
            z.start_file(*e, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"x").unwrap();
        }
        z.finish().unwrap();
        p
    }

    #[test]
    fn validation() {
        let d = tempfile::tempdir().unwrap();
        let rp = zip(d.path(), "rp.zip", &["pack.mcmeta", "assets/minecraft/x.png"]);
        assert!(validate(ContentKind::ResourcePack, &rp).is_ok());
        assert!(validate(ContentKind::DataPack, &rp).is_err());
        let dp = zip(d.path(), "dp.zip", &["pack.mcmeta", "data/ns/function/a.mcfunction"]);
        assert!(validate(ContentKind::DataPack, &dp).is_ok());
        let wrapped = zip(d.path(), "w.zip", &["MyPack/pack.mcmeta"]);
        assert!(validate(ContentKind::ResourcePack, &wrapped).unwrap_err().contains("inside a folder"));
        let sp = zip(d.path(), "sp.zip", &["shaders/final.fsh"]);
        assert!(validate(ContentKind::ShaderPack, &sp).is_ok());
        let pl = zip(d.path(), "pl.jar", &["plugin.yml", "a/B.class"]);
        assert!(validate(ContentKind::Plugin, &pl).is_ok());
        assert!(validate(ContentKind::Plugin, &rp).is_err());
    }

    #[test]
    fn add_never_replaces() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let root = safe.root().to_path_buf();
        let src = zip(&root, "rp.zip", &["pack.mcmeta"]);
        let dest = root.join("instances/a/resourcepacks");
        assert!(matches!(add_file(&safe, &src, &dest, "rp.zip").unwrap(), Added::Added(_)));
        assert!(matches!(add_file(&safe, &src, &dest, "rp.zip").unwrap(), Added::AlreadyThere(_)));
        let items = list_installed(ContentKind::ResourcePack, &dest);
        assert_eq!(items.len(), 1);
        assert!(add_file(&safe, &src, &dest, "../x.zip").is_err());
    }

    #[tokio::test]
    #[ignore]
    async fn live_search_each_kind() {
        let dir = tempfile::tempdir().unwrap();
        let paths = mclaunch_core::LauncherPaths::new(dir.path().to_path_buf());
        let safe = SafePath::new(dir.path()).unwrap();
        let http = mclaunch_download::Http::new(false).unwrap();
        let l = Loaders::new(mclaunch_download::Installer::new(paths, safe, http, 4));
        for kind in ContentKind::ALL {
            let f = ContentFilter {
                mc: Some("1.20.1".into()),
                loaders: if kind == ContentKind::Plugin { plugin_loaders("paper") } else { kind_loaders(kind) },
            };
            let hits = search(&l, None, Source::Modrinth, kind, "", &f).await.unwrap();
            assert!(!hits.is_empty(), "{kind:?}");
            let vs = list_versions(&l, None, kind, &hits[0].project).await.unwrap();
            let best = pick_best(&vs, &f).unwrap_or_else(|| panic!("{kind:?} {}", hits[0].project.title));
            println!("{kind:?}: {} -> {}", hits[0].project.title, best.file.file_name);
            let file = download(&l, kind, best, &f, &mclaunch_core::progress::noop_progress()).await.unwrap();
            let rel = file.strip_prefix(l.paths().cached_downloads_dir()).unwrap().to_string_lossy().into_owned();
            println!("   cached as Cached-Downloads/{rel}");
            assert!(rel.starts_with(kind.cache_category()), "{rel}");
            // a second install of the same version is served from the cache
            let msgs = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
            let m2 = msgs.clone();
            let p: ProgressFn = std::sync::Arc::new(move |p: Progress| m2.lock().unwrap().push(p.stage));
            let again = download(&l, kind, best, &f, &p).await.unwrap();
            assert_eq!(again, file);
            if best.file.sha1.is_some() || best.file.size.is_some() {
                assert!(msgs.lock().unwrap().iter().any(|m| m.contains("already downloaded")), "{kind:?} re-downloaded");
            }
            if kind != ContentKind::Modpack {
                validate(kind, &file).unwrap_or_else(|e| panic!("{kind:?}: {e}"));
            }
            let dest = l.paths().instances_dir().join("a").join(kind.modrinth_type());
            assert!(matches!(
                add_file(l.safe(), &file, &dest, &best.file.file_name).unwrap(),
                Added::Added(_)
            ));
        }
    }
}
