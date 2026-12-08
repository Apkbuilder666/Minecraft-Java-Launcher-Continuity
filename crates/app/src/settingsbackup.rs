//! Settings backup: the launcher settings, skins, capes and every
//! instance's settings (not its game files) in one small zip, to move to a
//! new computer or keep safe. Importing adds skins and capes without
//! replacing any, and creates missing instances (their game files download
//! when you press Play).

use std::io::{Read, Seek, Write};
use std::path::Path;

use mclaunch_core::instance::{list_instances, InstanceConfig, INSTANCE_FILE};
use mclaunch_core::{Config, LauncherPaths};
use mclaunch_safety::SafePath;
use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "mclaunch-settings.json";
/// Per-instance files that are settings, not game data.
const INSTANCE_FILES: [&str; 3] = [INSTANCE_FILE, "options.txt", "servers.dat"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub config: bool,
    /// Keep the CurseForge API key in the file.
    pub include_key: bool,
    pub skins: bool,
    pub capes: bool,
    pub instances: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self { config: true, include_key: false, skins: true, capes: true, instances: true }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    pub launcher_version: String,
    pub created: String,
    pub config: bool,
    pub skins: usize,
    pub capes: usize,
    pub instances: Vec<String>,
}

fn pngs(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn export(paths: &LauncherPaths, config: &Config, parts: Parts, out: impl Write + Seek) -> std::io::Result<Manifest> {
    let mut z = zip::ZipWriter::new(out);
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let put = |z: &mut zip::ZipWriter<_>, name: &str, data: &[u8]| -> std::io::Result<()> {
        z.start_file(name, o).map_err(std::io::Error::other)?;
        z.write_all(data)
    };
    let mut m = Manifest {
        format: 1,
        launcher_version: mclaunch_core::LAUNCHER_VERSION.to_string(),
        created: chrono::Local::now().to_rfc3339(),
        ..Default::default()
    };
    if parts.config {
        let mut c = config.clone();
        if !parts.include_key {
            c.curseforge_api_key.clear();
        }
        put(&mut z, "config.toml", toml::to_string_pretty(&c).map_err(std::io::Error::other)?.as_bytes())?;
        m.config = true;
    }
    if parts.skins {
        for p in pngs(&paths.skins_dir()) {
            put(&mut z, &format!("skins/{}", p.file_name().unwrap_or_default().to_string_lossy()), &std::fs::read(&p)?)?;
            m.skins += 1;
        }
        if let Ok(b) = std::fs::read(paths.skins_dir().join("skins.json")) {
            put(&mut z, "skins/skins.json", &b)?;
        }
    }
    if parts.capes {
        for p in pngs(&paths.capes_dir()) {
            put(&mut z, &format!("capes/{}", p.file_name().unwrap_or_default().to_string_lossy()), &std::fs::read(&p)?)?;
            m.capes += 1;
        }
    }
    if parts.instances {
        for inst in list_instances(paths) {
            let dir = inst.dir(paths);
            for f in INSTANCE_FILES {
                if let Ok(b) = std::fs::read(dir.join(f)) {
                    put(&mut z, &format!("instances/{}/{f}", inst.name), &b)?;
                }
            }
            m.instances.push(inst.name.clone());
        }
    }
    put(&mut z, MANIFEST, &serde_json::to_vec_pretty(&m).map_err(std::io::Error::other)?)?;
    z.finish().map_err(std::io::Error::other)?;
    Ok(m)
}

pub fn peek(path: &Path) -> Option<Manifest> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut s = String::new();
    z.by_name(MANIFEST).ok()?.take(1024 * 1024).read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok()
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    /// The imported settings, for the app to switch to.
    pub config: Option<Config>,
    pub skins_added: usize,
    pub capes_added: usize,
    pub same_skipped: usize,
    pub instances_created: Vec<String>,
    pub instances_updated: Vec<String>,
}

impl Report {
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.config.is_some() {
            parts.push("settings".to_string());
        }
        if self.skins_added > 0 {
            parts.push(format!("{} skin(s)", self.skins_added));
        }
        if self.capes_added > 0 {
            parts.push(format!("{} cape(s)", self.capes_added));
        }
        if !self.instances_created.is_empty() {
            parts.push(format!("{} new instance(s)", self.instances_created.len()));
        }
        if !self.instances_updated.is_empty() {
            parts.push(format!("settings of {} instance(s)", self.instances_updated.len()));
        }
        if parts.is_empty() {
            "Nothing new to import".into()
        } else {
            format!("Imported {}", parts.join(", "))
        }
    }
}

/// Add `name` (a PNG) to `dir` without replacing anything: identical files
/// are skipped, different ones get a free name. Returns whether it was added.
fn add_png(safe: &SafePath, dir: &Path, name: &str, data: &[u8]) -> Result<bool, String> {
    if !mclaunch_safety::is_plain_name(name) {
        return Ok(false);
    }
    let target = dir.join(name);
    if std::fs::read(&target).ok().as_deref() == Some(data) {
        return Ok(false);
    }
    let stem = name.strip_suffix(".png").unwrap_or(name);
    let mut path = target;
    let mut i = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({i}).png"));
        i += 1;
    }
    safe.create_new(&path, data).map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn import(paths: &LauncherPaths, safe: &SafePath, file: &Path, parts: Parts, current: &Config) -> Result<Report, String> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(file).map_err(|e| e.to_string())?).map_err(|e| format!("not a zip file: {e}"))?;
    if z.by_name(MANIFEST).is_err() {
        return Err("this is not an mclaunch settings backup".into());
    }
    let mut report = Report::default();
    let names: Vec<String> = z.file_names().map(str::to_string).collect();
    let read = |z: &mut zip::ZipArchive<std::fs::File>, n: &str| -> Result<Vec<u8>, String> {
        let mut b = Vec::new();
        z.by_name(n).map_err(|e| e.to_string())?.take(64 * 1024 * 1024).read_to_end(&mut b).map_err(|e| e.to_string())?;
        Ok(b)
    };

    if parts.config && names.iter().any(|n| n == "config.toml") {
        let text = String::from_utf8_lossy(&read(&mut z, "config.toml")?).into_owned();
        let mut c: Config = toml::from_str::<Config>(&text).map_err(|e| format!("config.toml: {e}"))?.sanitized();
        // Keep profiles from both, and this computer's key if the file has none.
        for a in &current.accounts {
            if !c.accounts.contains(a) {
                c.accounts.push(a.clone());
            }
        }
        if c.curseforge_api_key.is_empty() {
            c.curseforge_api_key = current.curseforge_api_key.clone();
        }
        report.config = Some(c);
    }
    for n in &names {
        if parts.skins && n.starts_with("skins/") && n.ends_with(".png") {
            let data = read(&mut z, n)?;
            match add_png(safe, &paths.skins_dir(), &n["skins/".len()..], &data)? {
                true => report.skins_added += 1,
                false => report.same_skipped += 1,
            }
        }
        if parts.capes && n.starts_with("capes/") && n.ends_with(".png") {
            let data = read(&mut z, n)?;
            match add_png(safe, &paths.capes_dir(), &n["capes/".len()..], &data)? {
                true => report.capes_added += 1,
                false => report.same_skipped += 1,
            }
        }
    }
    if parts.skins && names.iter().any(|n| n == "skins/skins.json") {
        // Merge arm models for skins we don't know yet.
        let theirs: serde_json::Value = serde_json::from_slice(&read(&mut z, "skins/skins.json")?).unwrap_or_default();
        let path = paths.skins_dir().join("skins.json");
        let mut ours: serde_json::Value = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(serde_json::json!({"models":{}}));
        if let (Some(t), Some(o)) = (theirs.get("models").and_then(|m| m.as_object()), ours.get_mut("models").and_then(|m| m.as_object_mut())) {
            for (k, v) in t {
                o.entry(k.clone()).or_insert(v.clone());
            }
        }
        safe.write(&path, &serde_json::to_vec_pretty(&ours).unwrap_or_default()).map_err(|e| e.to_string())?;
    }
    if parts.instances {
        let insts: std::collections::BTreeSet<String> = names
            .iter()
            .filter_map(|n| n.strip_prefix("instances/")?.split('/').next().map(str::to_string))
            .filter(|n| mclaunch_safety::is_plain_name(n))
            .collect();
        for name in insts {
            let toml_name = format!("instances/{name}/{INSTANCE_FILE}");
            if !names.contains(&toml_name) {
                continue;
            }
            let text = String::from_utf8_lossy(&read(&mut z, &toml_name)?).into_owned();
            let mut cfg: InstanceConfig = toml::from_str(&text).map_err(|e| format!("{toml_name}: {e}"))?;
            cfg.name = name.clone();
            let dir = paths.instance_dir(&name);
            let existing = InstanceConfig::load(&dir).ok();
            if let Some(old) = &existing {
                // Settings come from the backup; history stays this computer's.
                cfg.created = old.created;
                cfg.last_played = old.last_played;
                cfg.play_time_secs = old.play_time_secs;
                cfg.launches = old.launches;
                cfg.crashes = old.crashes;
                cfg.longest_session_secs = old.longest_session_secs;
                cfg.gpu = old.gpu.clone();
                cfg.gl_version = old.gl_version.clone();
            }
            cfg.save(paths, safe).map_err(|e| e.to_string())?;
            for sub in mclaunch_core::instance::INSTANCE_SUBDIRS {
                safe.create_dir_all(&dir.join(sub)).map_err(|e| e.to_string())?;
            }
            for f in ["options.txt", "servers.dat"] {
                let n = format!("instances/{name}/{f}");
                if names.contains(&n) {
                    safe.write(&dir.join(f), &read(&mut z, &n)?).map_err(|e| e.to_string())?;
                }
            }
            if existing.is_some() {
                report.instances_updated.push(name);
            } else {
                report.instances_created.push(name);
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let a = tempfile::tempdir().unwrap();
        let safe = SafePath::new(a.path()).unwrap();
        let paths = LauncherPaths::new(safe.root());
        paths.ensure_layout().unwrap();
        let cfg = Config {
            accounts: vec!["Steve".into()],
            curseforge_api_key: "secret".into(),
            accent: "#112233".into(),
            ..Default::default()
        };
        std::fs::write(paths.skins_dir().join("Me.png"), crate::skin::starter(false, crate::skin::ArmModel::Classic).encode_png()).unwrap();
        std::fs::write(paths.capes_dir().join("Red.png"), crate::cape::templates().remove(0).1.encode_png()).unwrap();
        let mut inst = InstanceConfig::new("Survival", "1.21.1", 4096);
        inst.max_memory_mb = 6144;
        inst.save(&paths, &safe).unwrap();
        std::fs::write(inst.dir(&paths).join("options.txt"), b"fov:0.5").unwrap();

        let out = a.path().join("backup.zip");
        let m = export(&paths, &cfg, Parts::default(), std::fs::File::create(&out).unwrap()).unwrap();
        assert_eq!((m.skins, m.capes, m.instances.len()), (1, 1, 1));
        assert_eq!(peek(&out).unwrap().instances, ["Survival"]);

        // A new computer.
        let b = tempfile::tempdir().unwrap();
        let safe2 = SafePath::new(b.path()).unwrap();
        let paths2 = LauncherPaths::new(safe2.root());
        paths2.ensure_layout().unwrap();
        let here = Config { accounts: vec!["Alex".into()], ..Default::default() };
        let r = import(&paths2, &safe2, &out, Parts::default(), &here).unwrap();
        let c = r.config.clone().unwrap();
        assert_eq!(c.accent, "#112233");
        assert!(c.curseforge_api_key.is_empty(), "the key is left out by default");
        assert!(c.accounts.contains(&"Steve".to_string()) && c.accounts.contains(&"Alex".to_string()));
        assert_eq!((r.skins_added, r.capes_added), (1, 1));
        assert_eq!(r.instances_created, ["Survival"]);
        let i2 = InstanceConfig::load(&paths2.instance_dir("Survival")).unwrap();
        assert_eq!(i2.max_memory_mb, 6144);
        assert!(paths2.instance_dir("Survival").join("options.txt").is_file());

        // Importing again adds nothing and replaces nothing.
        let r2 = import(&paths2, &safe2, &out, Parts::default(), &here).unwrap();
        assert_eq!((r2.skins_added, r2.capes_added), (0, 0));
        assert_eq!(r2.instances_updated, ["Survival"]);
        assert!(!r2.summary().is_empty());
    }
}
