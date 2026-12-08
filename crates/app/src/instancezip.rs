//! Share a whole instance as one zip (settings, mods, configs, packs and,
//! if wanted, worlds and screenshots), and import such a zip as a new
//! instance. For sharing only the mod list, `.mrpack` export goes through
//! the modpack creator.
//!
//! Layout: `mclaunch-instance.json` (what is inside), `instance.toml`, and
//! the game folder under `files/`.

use std::io::{Read, Seek, Write};
use std::path::Path;

use mclaunch_core::instance::{unique_name, InstanceConfig, INSTANCE_FILE};
use mclaunch_core::LauncherPaths;
use mclaunch_safety::SafePath;
use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "mclaunch-instance.json";

/// What goes into an exported instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    pub worlds: bool,
    pub mods: bool,
    pub config: bool,
    pub packs: bool,
    pub screenshots: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self { worlds: true, mods: true, config: true, packs: true, screenshots: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Worlds,
    Mods,
    Config,
    Packs,
    Screenshots,
    /// `options.txt`, `servers.dat` and other small files: always included.
    Settings,
    /// Logs, crash reports, caches: never included.
    Skip,
}

/// Which part a top-level entry of the game folder belongs to.
pub fn part_of(top: &str, rel: &str) -> Part {
    match top {
        "saves" => Part::Worlds,
        "mods" | "coremods" | "jarmods" => Part::Mods,
        "config" | "defaultconfigs" | "kubejs" | "scripts" => Part::Config,
        "resourcepacks" | "shaderpacks" | "texturepacks" => {
            // The launcher's own skin pack is rebuilt at every launch.
            if rel.contains(crate::skinpack::PACK_PREFIX) {
                Part::Skip
            } else {
                Part::Packs
            }
        }
        "screenshots" => Part::Screenshots,
        "logs" | "crash-reports" | "natives" | ".mixin.out" | ".fabric" | "debug" => Part::Skip,
        t if t == INSTANCE_FILE || t == "mclaunch-mods-scan.json" || t.ends_with(".log") => Part::Skip,
        _ => Part::Settings,
    }
}

impl ExportOptions {
    fn wants(&self, p: Part) -> bool {
        match p {
            Part::Worlds => self.worlds,
            Part::Mods => self.mods,
            Part::Config => self.config,
            Part::Packs => self.packs,
            Part::Screenshots => self.screenshots,
            Part::Settings => true,
            Part::Skip => false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub format: u32,
    pub name: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub launcher_version: String,
    pub worlds: bool,
    pub mods: bool,
    pub config: bool,
    pub packs: bool,
    pub screenshots: bool,
    /// Files under `files/`.
    pub files: usize,
}

/// Write the instance to `out`. Returns the manifest written.
pub fn export(
    paths: &LauncherPaths,
    inst: &InstanceConfig,
    opts: ExportOptions,
    out: impl Write + Seek,
) -> std::io::Result<Manifest> {
    let dir = inst.dir(paths);
    let mut z = zip::ZipWriter::new(out);
    let o = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut files = 0;
    let mut stack = vec![dir.clone()];
    while let Some(d) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&d)?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let rel = p.strip_prefix(&dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            let top = rel.split('/').next().unwrap_or("");
            if !opts.wants(part_of(top, &rel)) {
                continue;
            }
            let ft = e.file_type()?;
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() && !rel.ends_with("session.lock") {
                z.start_file(format!("files/{rel}"), o).map_err(std::io::Error::other)?;
                std::io::copy(&mut std::fs::File::open(&p)?, &mut z)?;
                files += 1;
            }
        }
    }
    // A fresh copy: no play history.
    let mut shared = inst.clone();
    shared.last_played = None;
    shared.play_time_secs = 0;
    shared.launches = 0;
    shared.crashes = 0;
    shared.longest_session_secs = 0;
    shared.gpu = None;
    shared.gl_version = None;
    shared.created = None;
    let toml = toml::to_string_pretty(&shared).map_err(std::io::Error::other)?;
    z.start_file(INSTANCE_FILE, o).map_err(std::io::Error::other)?;
    z.write_all(toml.as_bytes())?;
    let manifest = Manifest {
        format: 1,
        name: inst.name.clone(),
        mc_version: inst.mc_version.clone(),
        loader: inst.loader.label().to_string(),
        loader_version: inst.loader_version.clone(),
        launcher_version: mclaunch_core::LAUNCHER_VERSION.to_string(),
        worlds: opts.worlds,
        mods: opts.mods,
        config: opts.config,
        packs: opts.packs,
        screenshots: opts.screenshots,
        files,
    };
    z.start_file(MANIFEST, o).map_err(std::io::Error::other)?;
    z.write_all(&serde_json::to_vec_pretty(&manifest).map_err(std::io::Error::other)?)?;
    z.finish().map_err(std::io::Error::other)?;
    Ok(manifest)
}

/// Is this zip an exported instance? Returns its manifest.
pub fn peek(zip_path: &Path) -> Option<Manifest> {
    let f = std::fs::File::open(zip_path).ok()?;
    let mut z = zip::ZipArchive::new(f).ok()?;
    let mut e = z.by_name(MANIFEST).ok()?;
    let mut s = String::new();
    e.by_ref().take(1024 * 1024).read_to_string(&mut s).ok()?;
    serde_json::from_str(&s).ok()
}

/// Create a new instance from an exported zip, named `name` (made unique).
pub fn import(paths: &LauncherPaths, safe: &SafePath, zip_path: &Path, name: &str) -> Result<InstanceConfig, String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("not a zip file: {e}"))?;
    let mut cfg: InstanceConfig = {
        let mut e = z.by_name(INSTANCE_FILE).map_err(|_| "this zip is not an exported mclaunch instance")?;
        let mut s = String::new();
        e.by_ref().take(1024 * 1024).read_to_string(&mut s).map_err(|e| e.to_string())?;
        toml::from_str(&s).map_err(|e| format!("instance.toml: {e}"))?
    };
    let name = unique_name(paths, name.trim());
    mclaunch_core::instance::validate_name(&name)?;
    cfg.name = name.clone();
    cfg.created = Some(chrono::Utc::now());
    let dir = paths.instance_dir(&name);
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        if e.is_dir() {
            continue;
        }
        let Some(rel) = e.enclosed_name() else { continue };
        let Ok(inside) = rel.strip_prefix("files") else { continue };
        if inside.as_os_str().is_empty() {
            continue;
        }
        safe.create_new_from(&dir.join(inside), &mut e).map_err(|e| e.to_string())?;
    }
    for sub in mclaunch_core::instance::INSTANCE_SUBDIRS {
        safe.create_dir_all(&dir.join(sub)).map_err(|e| e.to_string())?;
    }
    cfg.save(paths, safe).map_err(|e| e.to_string())?;
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts() {
        assert_eq!(part_of("saves", "saves/w/level.dat"), Part::Worlds);
        assert_eq!(part_of("options.txt", "options.txt"), Part::Settings);
        assert_eq!(part_of("logs", "logs/latest.log"), Part::Skip);
        assert_eq!(part_of("resourcepacks", "resourcepacks/mclaunch-skin-abc.zip"), Part::Skip);
        assert_eq!(part_of("resourcepacks", "resourcepacks/Faithful.zip"), Part::Packs);
        assert_eq!(part_of(INSTANCE_FILE, INSTANCE_FILE), Part::Skip);
    }

    #[test]
    fn export_then_import() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let paths = LauncherPaths::new(safe.root());
        let mut inst = InstanceConfig::new("Pack", "1.20.1", 4096);
        inst.play_time_secs = 999;
        inst.launches = 4;
        inst.save(&paths, &safe).unwrap();
        let dir = inst.dir(&paths);
        crate::worlds::tests::make_world(&dir.join("saves"), "w", "World");
        std::fs::create_dir_all(dir.join("mods")).unwrap();
        std::fs::write(dir.join("mods/a.jar"), b"jar").unwrap();
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        std::fs::write(dir.join("logs/latest.log"), b"log").unwrap();
        std::fs::write(dir.join("options.txt"), b"fov:1").unwrap();

        let out = d.path().join("out.zip");
        let opts = ExportOptions { worlds: false, ..Default::default() };
        let m = export(&paths, &inst, opts, std::fs::File::create(&out).unwrap()).unwrap();
        assert!(!m.worlds);
        assert_eq!(peek(&out).unwrap().name, "Pack");
        assert!(peek(&dir.join("options.txt")).is_none());

        let new = import(&paths, &safe, &out, "Pack").unwrap();
        assert_eq!(new.name, "Pack (2)");
        assert_eq!(new.play_time_secs, 0, "a shared copy has no play history");
        assert_eq!(new.launches, 0);
        let nd = new.dir(&paths);
        assert!(nd.join("mods/a.jar").is_file());
        assert!(nd.join("options.txt").is_file());
        assert!(!nd.join("logs/latest.log").exists());
        assert!(!nd.join("saves/w").exists(), "worlds were left out");
        assert!(nd.join("saves").is_dir());
        let loaded = InstanceConfig::load(&nd).unwrap();
        assert_eq!(loaded.name, "Pack (2)");
    }
}
