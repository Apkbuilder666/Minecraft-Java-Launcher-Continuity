//! Disk usage of the launcher folder, grouped the way a person thinks about
//! it (worlds, backups, downloads cache, game versions, Java, …), and the
//! clean-up actions that are safe: only data that is re-downloaded or
//! rebuilt when needed, or backups the user asked to thin out. Worlds,
//! mods and other user data are never cleaned here.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use mclaunch_core::LauncherPaths;
use mclaunch_safety::SafePath;

use crate::worlds::dir_size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupKind {
    Worlds,
    Backups,
    Instances,
    Downloads,
    Versions,
    Libraries,
    Java,
    Servers,
    Cache,
    Logs,
}

impl GroupKind {
    pub fn label(self) -> &'static str {
        match self {
            GroupKind::Worlds => "Worlds",
            GroupKind::Backups => "World backups",
            GroupKind::Instances => "Mods, packs & configs",
            GroupKind::Downloads => "Cached-Downloads",
            GroupKind::Versions => "Game versions",
            GroupKind::Libraries => "Libraries & assets",
            GroupKind::Java => "Java",
            GroupKind::Servers => "Servers",
            GroupKind::Cache => "Launcher cache",
            GroupKind::Logs => "Logs",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            GroupKind::Worlds => "Your saves. Manage them on the Worlds screen.",
            GroupKind::Backups => "World backups (manual and automatic before each launch).",
            GroupKind::Instances => "Everything else in your instances: mods, resource and shader packs, configs, screenshots.",
            GroupKind::Downloads => "Every mod, pack and plugin downloaded, kept so installing it again is instant.",
            GroupKind::Versions => "Minecraft and loader versions. A version no instance uses is marked unused.",
            GroupKind::Libraries => "Shared game libraries and sounds/textures (assets). Needed to play.",
            GroupKind::Java => "Your Java archives and the runtimes unpacked from them.",
            GroupKind::Servers => "Local servers, with their worlds and plugins.",
            GroupKind::Cache => "Version lists, natives and other files the launcher rebuilds.",
            GroupKind::Logs => "Launcher logs and exported game logs.",
        }
    }
}

/// A clean-up the user can run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cleanup {
    /// All of `Cached-Downloads/`, or one category folder of it.
    Downloads(Option<String>),
    /// One version folder no instance or server uses.
    Version(String),
    /// Every unused version.
    UnusedVersions(Vec<String>),
    /// `java/.extracted` (unpacked again from the archives when needed).
    ExtractedJava,
    /// `cache/`.
    Cache,
    /// Log files older than a week.
    OldLogs,
    /// Automatic world backups beyond the newest one per world.
    ThinBackups(Option<String>),
}

impl Cleanup {
    pub fn label(&self) -> String {
        match self {
            Cleanup::Downloads(None) => "Clear the whole download cache".into(),
            Cleanup::Downloads(Some(c)) => format!("Clear cached {c} files"),
            Cleanup::Version(v) => format!("Remove version {v}"),
            Cleanup::UnusedVersions(v) => format!("Remove {} unused version(s)", v.len()),
            Cleanup::ExtractedJava => "Remove unpacked Java runtimes".into(),
            Cleanup::Cache => "Clear the launcher cache".into(),
            Cleanup::OldLogs => "Delete logs older than 7 days".into(),
            Cleanup::ThinBackups(None) => "Keep only the newest automatic backup of each world".into(),
            Cleanup::ThinBackups(Some(i)) => format!("Keep only the newest automatic backup of each world in {i}"),
        }
    }

    /// What happens, for the confirmation window.
    pub fn effect(&self) -> &'static str {
        match self {
            Cleanup::Downloads(_) => "Installed mods and packs stay installed. Installing the same file again downloads it again.",
            Cleanup::Version(_) | Cleanup::UnusedVersions(_) => "No instance uses these. They download again if an instance needs them later.",
            Cleanup::ExtractedJava => "Your Java archives stay. Java is unpacked again the next time a game needs it.",
            Cleanup::Cache => "Version lists and other cached files are fetched or rebuilt when needed.",
            Cleanup::OldLogs => "Logs from the last 7 days are kept.",
            Cleanup::ThinBackups(_) => "Backups you made yourself, and the newest automatic one of every world, are kept. This cannot be undone.",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub label: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub note: Option<String>,
    pub cleanup: Option<Cleanup>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub kind: GroupKind,
    pub bytes: u64,
    pub path: Option<PathBuf>,
    pub items: Vec<Item>,
    pub cleanup: Option<Cleanup>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Usage {
    pub groups: Vec<Group>,
    pub total: u64,
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn name_of(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Versions an instance or server needs (with the versions they inherit).
pub fn used_versions(paths: &LauncherPaths) -> BTreeSet<String> {
    let mut want: Vec<String> = mclaunch_core::instance::list_instances(paths)
        .into_iter()
        .flat_map(|i| {
            // a ModLoader instance's jar with its jar mods
            let jar = (i.loader == mclaunch_core::LoaderKind::ModLoader)
                .then(|| mclaunch_loaders::jarmods::version_id(&i.version_id, &i.name));
            [i.version_id, i.mc_version].into_iter().chain(jar)
        })
        .chain(mclaunch_server::list_servers(paths).into_iter().map(|s| s.mc_version))
        .filter(|v| !v.is_empty())
        .collect();
    let mut used = BTreeSet::new();
    while let Some(v) = want.pop() {
        if !used.insert(v.clone()) {
            continue;
        }
        let parent = std::fs::read(paths.version_json(&v))
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|j| j.get("inheritsFrom").and_then(|p| p.as_str()).map(str::to_string));
        if let Some(p) = parent {
            want.push(p);
        }
    }
    used
}

/// Measure everything (blocking; run it off the UI thread).
pub fn measure(paths: &LauncherPaths) -> Usage {
    let mut groups = Vec::new();

    // Instances: worlds vs. the rest.
    let mut worlds = Vec::new();
    let mut rest = Vec::new();
    for inst in children(&paths.instances_dir()).into_iter().filter(|p| p.is_dir()) {
        let total = dir_size(&inst);
        let saves = dir_size(&inst.join("saves"));
        let name = name_of(&inst);
        if saves > 0 {
            worlds.push(Item { label: name.clone(), path: inst.join("saves"), bytes: saves, note: None, cleanup: None });
        }
        rest.push(Item { label: name, path: inst.clone(), bytes: total.saturating_sub(saves), note: None, cleanup: None });
    }
    groups.push(group(GroupKind::Worlds, None, worlds, None));
    groups.push(group(GroupKind::Instances, Some(paths.instances_dir()), rest, None));

    // Backups per instance.
    let bdir = paths.backups_dir().join("worlds");
    let backups: Vec<Item> = children(&bdir)
        .into_iter()
        .filter(|p| p.is_dir())
        .map(|p| {
            let n = name_of(&p);
            Item { bytes: dir_size(&p), label: n.clone(), path: p, note: None, cleanup: Some(Cleanup::ThinBackups(Some(n))) }
        })
        .collect();
    let thin = (!backups.is_empty()).then_some(Cleanup::ThinBackups(None));
    groups.push(group(GroupKind::Backups, Some(paths.backups_dir()), backups, thin));

    // Cached-Downloads per category.
    let cd = paths.cached_downloads_dir();
    let cats: Vec<Item> = children(&cd)
        .into_iter()
        .filter(|p| p.is_dir())
        .map(|p| {
            let n = name_of(&p);
            Item { bytes: dir_size(&p), label: n.clone(), path: p, note: None, cleanup: Some(Cleanup::Downloads(Some(n))) }
        })
        .collect();
    let clear = cats.iter().any(|c| c.bytes > 0).then_some(Cleanup::Downloads(None));
    groups.push(group(GroupKind::Downloads, Some(cd), cats, clear));

    // Versions, with unused ones marked.
    let used = used_versions(paths);
    let mut unused = Vec::new();
    let versions: Vec<Item> = children(&paths.versions_dir())
        .into_iter()
        .filter(|p| p.is_dir())
        .map(|p| {
            let id = name_of(&p);
            let is_used = used.contains(&id);
            if !is_used {
                unused.push(id.clone());
            }
            Item {
                bytes: dir_size(&p),
                note: (!is_used).then(|| "unused".to_string()),
                cleanup: (!is_used).then(|| Cleanup::Version(id.clone())),
                label: id,
                path: p,
            }
        })
        .collect();
    let remove_unused = (!unused.is_empty()).then_some(Cleanup::UnusedVersions(unused));
    groups.push(group(GroupKind::Versions, Some(paths.versions_dir()), versions, remove_unused));

    let libs = vec![
        Item { label: "libraries".into(), bytes: dir_size(&paths.libraries_dir()), path: paths.libraries_dir(), note: None, cleanup: None },
        Item { label: "assets".into(), bytes: dir_size(&paths.assets_dir()), path: paths.assets_dir(), note: None, cleanup: None },
    ];
    groups.push(group(GroupKind::Libraries, None, libs, None));

    let extracted = paths.java_extracted_dir();
    let ex_size = dir_size(&extracted);
    let java = vec![
        Item {
            label: "archives".into(),
            bytes: dir_size(&paths.java_dir()).saturating_sub(ex_size),
            path: paths.java_dir(),
            note: None,
            cleanup: None,
        },
        Item {
            label: "unpacked runtimes".into(),
            bytes: ex_size,
            path: extracted,
            note: None,
            cleanup: (ex_size > 0).then_some(Cleanup::ExtractedJava),
        },
    ];
    groups.push(group(GroupKind::Java, Some(paths.java_dir()), java, None));

    let servers: Vec<Item> = children(&paths.servers_dir())
        .into_iter()
        .filter(|p| p.is_dir())
        .map(|p| Item { label: name_of(&p), bytes: dir_size(&p), path: p, note: None, cleanup: None })
        .collect();
    groups.push(group(GroupKind::Servers, Some(paths.servers_dir()), servers, None));

    let cache_size = dir_size(&paths.cache_dir());
    let cache = vec![Item {
        label: "cache".into(),
        bytes: cache_size,
        path: paths.cache_dir(),
        note: None,
        cleanup: None,
    }];
    groups.push(group(GroupKind::Cache, Some(paths.cache_dir()), cache, (cache_size > 0).then_some(Cleanup::Cache)));

    let logs_size = dir_size(&paths.logs_dir());
    groups.push(Group {
        kind: GroupKind::Logs,
        bytes: logs_size,
        path: Some(paths.logs_dir()),
        items: Vec::new(),
        cleanup: (logs_size > 0).then_some(Cleanup::OldLogs),
    });

    groups.retain(|g| g.bytes > 0 || matches!(g.kind, GroupKind::Worlds | GroupKind::Downloads));
    groups.sort_by_key(|g| std::cmp::Reverse(g.bytes));
    let total = groups.iter().map(|g| g.bytes).sum();
    Usage { groups, total }
}

fn group(kind: GroupKind, path: Option<PathBuf>, mut items: Vec<Item>, cleanup: Option<Cleanup>) -> Group {
    items.sort_by_key(|i| std::cmp::Reverse(i.bytes));
    Group { kind, bytes: items.iter().map(|i| i.bytes).sum(), path, items, cleanup }
}

/// Run a clean-up. Returns the bytes freed.
pub fn run(paths: &LauncherPaths, safe: &SafePath, c: &Cleanup, keep_backups: usize) -> Result<u64, String> {
    let err = |e: mclaunch_safety::SafetyError| e.to_string();
    let before = |p: &Path| dir_size(p);
    match c {
        Cleanup::Downloads(cat) => {
            let dir = match cat {
                Some(c) => paths.cached_downloads_dir().join(c),
                None => paths.cached_downloads_dir(),
            };
            let n = before(&dir);
            safe.remove_dir_all(&dir).map_err(err)?;
            safe.create_dir_all(&paths.cached_downloads_dir()).map_err(err)?;
            Ok(n)
        }
        Cleanup::Version(v) => remove_versions(paths, safe, std::slice::from_ref(v)),
        Cleanup::UnusedVersions(list) => remove_versions(paths, safe, list),
        Cleanup::ExtractedJava => {
            let dir = paths.java_extracted_dir();
            let n = before(&dir);
            safe.remove_dir_all(&dir).map_err(err)?;
            safe.create_dir_all(&dir).map_err(err)?;
            Ok(n)
        }
        Cleanup::Cache => {
            let dir = paths.cache_dir();
            let n = before(&dir);
            safe.remove_dir_all(&dir).map_err(err)?;
            safe.create_dir_all(&dir).map_err(err)?;
            Ok(n)
        }
        Cleanup::OldLogs => {
            let week = std::time::Duration::from_secs(7 * 24 * 3600);
            let mut freed = 0;
            let mut stack = vec![paths.logs_dir()];
            while let Some(d) = stack.pop() {
                for p in children(&d) {
                    if p.is_dir() {
                        stack.push(p);
                        continue;
                    }
                    let Ok(meta) = std::fs::metadata(&p) else { continue };
                    let old = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > week);
                    if old && safe.remove_file(&p).is_ok() {
                        freed += meta.len();
                    }
                }
            }
            Ok(freed)
        }
        Cleanup::ThinBackups(inst) => {
            let root = paths.backups_dir().join("worlds");
            let insts: Vec<String> = match inst {
                Some(i) => vec![i.clone()],
                None => children(&root).iter().map(|p| name_of(p)).collect(),
            };
            let n = before(&root);
            for i in insts {
                for w in children(&root.join(&i)) {
                    crate::worlds::prune_auto_backups(paths, safe, &i, &name_of(&w), keep_backups);
                }
            }
            Ok(n.saturating_sub(before(&root)))
        }
    }
}

fn remove_versions(paths: &LauncherPaths, safe: &SafePath, ids: &[String]) -> Result<u64, String> {
    let used = used_versions(paths);
    let mut freed = 0;
    for id in ids {
        if used.contains(id) {
            return Err(format!("{id} is used by an instance or server"));
        }
        if !mclaunch_safety::is_plain_name(id) {
            continue;
        }
        let dir = paths.version_dir(id);
        freed += dir_size(&dir);
        safe.remove_dir_all(&dir).map_err(|e| e.to_string())?;
        let _ = safe.remove_file(&paths.integrity_file(id));
    }
    Ok(freed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mclaunch_core::InstanceConfig;

    #[test]
    fn measures_and_cleans() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let paths = LauncherPaths::new(safe.root());
        paths.ensure_layout().unwrap();
        let inst = InstanceConfig::new("A", "1.20.1", 2048);
        inst.save(&paths, &safe).unwrap();
        crate::worlds::tests::make_world(&inst.dir(&paths).join("saves"), "w", "W");
        for (id, parent) in [("1.20.1", None), ("fabric-1.20.1", Some("1.20.1")), ("1.8.9", None)] {
            std::fs::create_dir_all(paths.version_dir(id)).unwrap();
            let json = match parent {
                Some(p) => format!(r#"{{"id":"{id}","inheritsFrom":"{p}"}}"#),
                None => format!(r#"{{"id":"{id}"}}"#),
            };
            std::fs::write(paths.version_json(id), json).unwrap();
            std::fs::write(paths.version_dir(id).join("x.jar"), vec![0u8; 1000]).unwrap();
        }
        let mut cfg = inst.clone();
        cfg.version_id = "fabric-1.20.1".into();
        cfg.save(&paths, &safe).unwrap();
        std::fs::create_dir_all(paths.cached_downloads_dir().join("mod")).unwrap();
        std::fs::write(paths.cached_downloads_dir().join("mod/a.jar"), vec![1u8; 3000]).unwrap();

        let used = used_versions(&paths);
        assert!(used.contains("1.20.1") && used.contains("fabric-1.20.1") && !used.contains("1.8.9"));

        let u = measure(&paths);
        let versions = u.groups.iter().find(|g| g.kind == GroupKind::Versions).unwrap();
        assert_eq!(versions.cleanup, Some(Cleanup::UnusedVersions(vec!["1.8.9".into()])));
        assert!(u.groups.iter().any(|g| g.kind == GroupKind::Worlds && g.bytes >= 5000));
        assert!(u.total > 0);

        // A used version can't be removed; an unused one can.
        assert!(run(&paths, &safe, &Cleanup::Version("1.20.1".into()), 1).is_err());
        assert!(run(&paths, &safe, &Cleanup::Version("1.8.9".into()), 1).unwrap() >= 1000);
        assert!(!paths.version_dir("1.8.9").exists());
        assert_eq!(run(&paths, &safe, &Cleanup::Downloads(None), 1).unwrap(), 3000);
        assert!(paths.cached_downloads_dir().is_dir());
        // Worlds are never touched.
        assert!(inst.dir(&paths).join("saves/w/level.dat").is_file());
    }
}
