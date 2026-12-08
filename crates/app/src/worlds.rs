//! Worlds of an instance: list them (name, size, last played, mode,
//! version) from `saves/<world>/level.dat`, back them up to zips in
//! `backups/worlds/<instance>/<world>/`, restore, copy between instances,
//! import and export.
//!
//! `saves/` is user data: worlds are only ever *added* there (a restore or
//! import that would replace a world first moves the old folder to the
//! recycle bin, which is the only removal allowed).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, TimeZone, Utc};
use mclaunch_core::LauncherPaths;
use mclaunch_safety::SafePath;

/// One world folder in `saves/`.
#[derive(Debug, Clone, PartialEq)]
pub struct World {
    /// Folder name in `saves/`.
    pub folder: String,
    /// Name shown in game (`LevelName`), else the folder name.
    pub name: String,
    pub size: u64,
    pub last_played: Option<DateTime<Utc>>,
    pub game_mode: Option<GameMode>,
    pub hardcore: bool,
    pub cheats: bool,
    /// Minecraft version the world was last saved with (1.9+ worlds).
    pub version: Option<String>,
    /// `icon.png` of the world, if any.
    pub icon: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameMode {
    Survival,
    Creative,
    Adventure,
    Spectator,
}

impl GameMode {
    pub fn label(self) -> &'static str {
        match self {
            GameMode::Survival => "Survival",
            GameMode::Creative => "Creative",
            GameMode::Adventure => "Adventure",
            GameMode::Spectator => "Spectator",
        }
    }
}

// ------------------------------------------------------------------ NBT

/// The few `level.dat` fields the world list shows.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LevelInfo {
    pub name: Option<String>,
    pub last_played_ms: Option<i64>,
    pub game_type: Option<i32>,
    pub hardcore: bool,
    pub cheats: bool,
    pub version: Option<String>,
}

struct Nbt<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Nbt<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.pos..self.pos.checked_add(n)?)?;
        self.pos += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|s| s[0])
    }
    fn i16(&mut self) -> Option<i16> {
        self.take(2).map(|s| i16::from_be_bytes([s[0], s[1]]))
    }
    fn i32(&mut self) -> Option<i32> {
        self.take(4).map(|s| i32::from_be_bytes(s.try_into().unwrap()))
    }
    fn i64(&mut self) -> Option<i64> {
        self.take(8).map(|s| i64::from_be_bytes(s.try_into().unwrap()))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.i16()? as u16 as usize;
        self.take(n).map(|s| String::from_utf8_lossy(s).into_owned())
    }

    /// Skip a payload of `tag` (depth-limited).
    fn skip(&mut self, tag: u8, depth: u32) -> Option<()> {
        if depth > 64 {
            return None;
        }
        match tag {
            1 => self.take(1).map(|_| ()),
            2 => self.take(2).map(|_| ()),
            3 | 5 => self.take(4).map(|_| ()),
            4 | 6 => self.take(8).map(|_| ()),
            7 => {
                let n = self.i32()?.max(0) as usize;
                self.take(n).map(|_| ())
            }
            8 => self.string().map(|_| ()),
            9 => {
                let t = self.u8()?;
                let n = self.i32()?.max(0);
                for _ in 0..n {
                    self.skip(t, depth + 1)?;
                }
                Some(())
            }
            10 => loop {
                let t = self.u8()?;
                if t == 0 {
                    return Some(());
                }
                self.string()?;
                self.skip(t, depth + 1)?;
            },
            11 => {
                let n = self.i32()?.max(0) as usize;
                self.take(n.checked_mul(4)?).map(|_| ())
            }
            12 => {
                let n = self.i32()?.max(0) as usize;
                self.take(n.checked_mul(8)?).map(|_| ())
            }
            _ => None,
        }
    }

    /// Read a compound, calling `f(name, tag, self)` for each entry; `f`
    /// returns true if it consumed the payload.
    fn compound(&mut self, depth: u32, f: &mut dyn FnMut(&str, u8, &mut Nbt<'a>, u32) -> Option<bool>) -> Option<()> {
        loop {
            let t = self.u8()?;
            if t == 0 {
                return Some(());
            }
            let name = self.string()?;
            if !f(&name, t, self, depth)? {
                self.skip(t, depth + 1)?;
            }
        }
    }
}

/// Read `level.dat` (gzip-compressed NBT, or raw NBT).
pub fn read_level(bytes: &[u8]) -> Option<LevelInfo> {
    let mut raw = Vec::new();
    if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(bytes)
            .take(64 * 1024 * 1024)
            .read_to_end(&mut raw)
            .ok()?;
    } else {
        raw = bytes.to_vec();
    }
    let mut n = Nbt { b: &raw, pos: 0 };
    if n.u8()? != 10 {
        return None;
    }
    n.string()?;
    let mut info = LevelInfo::default();
    n.compound(0, &mut |name, tag, n, depth| {
        if name != "Data" || tag != 10 {
            return Some(false);
        }
        n.compound(depth + 1, &mut |key, tag, n, depth| {
            Some(match (key, tag) {
                ("LevelName", 8) => {
                    info.name = n.string();
                    true
                }
                ("LastPlayed", 4) => {
                    info.last_played_ms = n.i64();
                    true
                }
                ("GameType", 3) => {
                    info.game_type = n.i32();
                    true
                }
                ("hardcore", 1) => {
                    info.hardcore = n.u8()? != 0;
                    true
                }
                ("allowCommands", 1) => {
                    info.cheats = n.u8()? != 0;
                    true
                }
                ("Version", 10) => {
                    n.compound(depth + 1, &mut |k, t, n, _| {
                        Some(if k == "Name" && t == 8 {
                            info.version = n.string();
                            true
                        } else {
                            false
                        })
                    })?;
                    true
                }
                _ => false,
            })
        })?;
        Some(true)
    })?;
    Some(info)
}

// ------------------------------------------------------------------ list

/// Total size of a folder (files only, symlinks not followed).
pub fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                total += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    total
}

/// Newest modification time of any file in a folder.
pub fn newest_mtime(dir: &Path) -> Option<std::time::SystemTime> {
    let mut best = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                stack.push(e.path());
            } else if let Ok(t) = meta.modified() {
                if best.is_none_or(|b| t > b) {
                    best = Some(t);
                }
            }
        }
    }
    best
}

/// Is this folder a world (has `level.dat`)?
pub fn is_world(dir: &Path) -> bool {
    dir.join("level.dat").is_file()
}

pub fn read_world(dir: &Path) -> Option<World> {
    if !is_world(dir) {
        return None;
    }
    let folder = dir.file_name()?.to_string_lossy().into_owned();
    let info = std::fs::read(dir.join("level.dat")).ok().and_then(|b| read_level(&b)).unwrap_or_default();
    let last_played = info
        .last_played_ms
        .filter(|ms| *ms > 0)
        .and_then(|ms| Utc.timestamp_millis_opt(ms).single())
        .or_else(|| {
            std::fs::metadata(dir.join("level.dat"))
                .and_then(|m| m.modified())
                .ok()
                .map(DateTime::<Utc>::from)
        });
    let game_mode = info.game_type.map(|g| match g {
        1 => GameMode::Creative,
        2 => GameMode::Adventure,
        3 => GameMode::Spectator,
        _ => GameMode::Survival,
    });
    let icon = Some(dir.join("icon.png")).filter(|p| p.is_file());
    Some(World {
        name: info.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| folder.clone()),
        folder,
        size: dir_size(dir),
        last_played,
        game_mode,
        hardcore: info.hardcore,
        cheats: info.cheats,
        version: info.version,
        icon,
    })
}

/// Every world of an instance, most recently played first.
pub fn list_worlds(instance_dir: &Path) -> Vec<World> {
    let Ok(rd) = std::fs::read_dir(instance_dir.join("saves")) else {
        return Vec::new();
    };
    let mut out: Vec<World> = rd.flatten().filter_map(|e| read_world(&e.path())).collect();
    out.sort_by(|a, b| b.last_played.cmp(&a.last_played).then_with(|| a.name.cmp(&b.name)));
    out
}

// ------------------------------------------------------------------ zip

/// Zip a folder: every file goes under `top/` in the archive.
pub fn zip_dir(src: &Path, top: &str, out: impl Write + std::io::Seek) -> std::io::Result<u64> {
    let mut z = zip::ZipWriter::new(out);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut files = 0;
    let mut stack = vec![src.to_path_buf()];
    while let Some(d) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&d)?.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let ft = e.file_type()?;
            let rel = p.strip_prefix(src).unwrap_or(&p);
            let name = format!("{top}/{}", rel.to_string_lossy().replace('\\', "/"));
            if ft.is_dir() {
                z.add_directory(format!("{name}/"), opts).map_err(std::io::Error::other)?;
                stack.push(p);
            } else if ft.is_file() {
                // session.lock is held by a running game; it's not needed.
                if rel == Path::new("session.lock") {
                    continue;
                }
                z.start_file(name, opts).map_err(std::io::Error::other)?;
                let mut f = std::fs::File::open(&p)?;
                std::io::copy(&mut f, &mut z)?;
                files += 1;
            }
        }
    }
    z.finish().map_err(std::io::Error::other)?;
    Ok(files)
}

/// Where the world sits in a zip: `""` when `level.dat` is at the root,
/// else the folder that holds it (`MyWorld/`). `None` if no world inside.
pub fn world_root_in_zip(names: &[String]) -> Option<String> {
    names
        .iter()
        .filter(|n| n.ends_with("level.dat") && !n.contains("__MACOSX"))
        .filter_map(|n| {
            let prefix = n.strip_suffix("level.dat")?;
            (prefix.is_empty() || prefix.ends_with('/')).then(|| prefix.to_string())
        })
        .min_by_key(|p| p.matches('/').count())
}

/// Extract the world in `zip` into the new folder `dest` (must not exist).
pub fn extract_world(safe: &SafePath, zip_path: &Path, dest: &Path) -> Result<u64, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(file).map_err(|e| format!("not a zip file: {e}"))?;
    let names: Vec<String> = z.file_names().map(str::to_string).collect();
    let root = world_root_in_zip(&names).ok_or("there is no world (level.dat) in this zip")?;
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    let mut n = 0;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = e.enclosed_name() else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        let Some(inside) = rel.strip_prefix(&root) else { continue };
        if inside.is_empty() || e.is_dir() {
            continue;
        }
        let target = dest.join(inside);
        safe.create_new_from(&target, &mut e).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(n)
}

/// Copy a world folder to the new folder `dest`.
pub fn copy_world(safe: &SafePath, src: &Path, dest: &Path) -> Result<u64, String> {
    if dest.exists() {
        return Err(format!("{} already exists", dest.display()));
    }
    let mut n = 0;
    let mut stack = vec![src.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).map_err(|e| e.to_string())?.flatten() {
            let p = e.path();
            let rel = p.strip_prefix(src).unwrap_or(&p).to_path_buf();
            let ft = e.file_type().map_err(|e| e.to_string())?;
            if ft.is_dir() {
                safe.create_dir_all(&dest.join(&rel)).map_err(|e| e.to_string())?;
                stack.push(p);
            } else if ft.is_file() && rel != Path::new("session.lock") {
                safe.copy_new(&p, &dest.join(&rel)).map_err(|e| e.to_string())?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// A free folder name in `saves/` based on `base`.
pub fn free_folder(saves: &Path, base: &str) -> String {
    let base: String = base
        .chars()
        .map(|c| if c.is_alphanumeric() || " _-()'.".contains(c) { c } else { '_' })
        .collect();
    let base = base.trim().trim_matches('.').to_string();
    let base = if base.is_empty() { "World".to_string() } else { base };
    if !saves.join(&base).exists() {
        return base;
    }
    (2..).map(|i| format!("{base} ({i})")).find(|n| !saves.join(n).exists()).expect("a free name")
}

// --------------------------------------------------------------- backups

#[derive(Debug, Clone, PartialEq)]
pub struct Backup {
    pub path: PathBuf,
    pub created: DateTime<Local>,
    pub size: u64,
    /// Made automatically before a launch.
    pub auto: bool,
}

/// `World-2026-12-08_14-30-05[-auto].zip`
fn backup_name(folder: &str, when: DateTime<Local>, auto: bool) -> String {
    format!(
        "{folder}-{}{}.zip",
        when.format("%Y-%m-%d_%H-%M-%S"),
        if auto { "-auto" } else { "" }
    )
}

fn parse_backup_name(file: &str) -> Option<(DateTime<Local>, bool)> {
    let stem = file.strip_suffix(".zip")?;
    let (stem, auto) = match stem.strip_suffix("-auto") {
        Some(s) => (s, true),
        None => (stem, false),
    };
    let stamp = stem.get(stem.len().checked_sub(19)?..)?;
    let naive = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H-%M-%S").ok()?;
    Some((Local.from_local_datetime(&naive).single()?, auto))
}

/// Backups of one world, newest first.
pub fn list_backups(paths: &LauncherPaths, instance: &str, folder: &str) -> Vec<Backup> {
    let Ok(rd) = std::fs::read_dir(paths.world_backups_dir(instance, folder)) else {
        return Vec::new();
    };
    let mut out: Vec<Backup> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (created, auto) = parse_backup_name(&name)?;
            Some(Backup {
                size: e.metadata().map(|m| m.len()).unwrap_or(0),
                path: e.path(),
                created,
                auto,
            })
        })
        .collect();
    out.sort_by_key(|b| std::cmp::Reverse(b.created));
    out
}

/// Zip a world into its backup folder. Returns the new backup.
pub fn backup_world(
    paths: &LauncherPaths,
    safe: &SafePath,
    instance: &str,
    folder: &str,
    auto: bool,
) -> Result<Backup, String> {
    let src = paths.instance_dir(instance).join("saves").join(folder);
    if !is_world(&src) {
        return Err(format!("{folder} is not a world"));
    }
    let dir = paths.world_backups_dir(instance, folder);
    safe.create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut now = Local::now();
    let mut path = dir.join(backup_name(folder, now, auto));
    while path.exists() {
        now += chrono::Duration::seconds(1);
        path = dir.join(backup_name(folder, now, auto));
    }
    // Write next to it, then move into place, so a half backup never lists.
    let tmp = dir.join(format!(".{}.part", backup_name(folder, now, auto)));
    let res = std::fs::File::create(&tmp)
        .and_then(|f| zip_dir(&src, folder, std::io::BufWriter::new(f)));
    if let Err(e) = res {
        let _ = safe.remove_file(&tmp);
        return Err(format!("could not back up {folder}: {e}"));
    }
    safe.rename(&tmp, &path).map_err(|e| e.to_string())?;
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    Ok(Backup { path, created: now, size, auto })
}

/// Keep the newest `keep` automatic backups of a world (manual backups
/// are never removed). Returns how many were deleted.
pub fn prune_auto_backups(paths: &LauncherPaths, safe: &SafePath, instance: &str, folder: &str, keep: usize) -> usize {
    let autos: Vec<Backup> = list_backups(paths, instance, folder).into_iter().filter(|b| b.auto).collect();
    let mut n = 0;
    for b in autos.into_iter().skip(keep) {
        if safe.remove_file(&b.path).is_ok() {
            n += 1;
        }
    }
    n
}

/// Before a launch: back up every world that changed since its newest
/// backup, then keep the newest `keep` automatic ones. Returns the folders
/// backed up.
pub fn auto_backup(paths: &LauncherPaths, safe: &SafePath, instance: &str, keep: usize) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    for w in list_worlds(&paths.instance_dir(instance)) {
        let dir = paths.instance_dir(instance).join("saves").join(&w.folder);
        let newest = list_backups(paths, instance, &w.folder).into_iter().next();
        let changed = match (newest, newest_mtime(&dir)) {
            (Some(b), Some(m)) => DateTime::<Local>::from(m) > b.created,
            _ => true,
        };
        if changed {
            backup_world(paths, safe, instance, &w.folder, true)?;
            done.push(w.folder.clone());
        }
        prune_auto_backups(paths, safe, instance, &w.folder, keep.max(1));
    }
    Ok(done)
}

/// Put a backup back. The current world folder (if any) goes to the
/// recycle bin first. With `as_copy`, the backup is restored next to it
/// under a new name instead.
pub fn restore_backup(
    paths: &LauncherPaths,
    safe: &SafePath,
    instance: &str,
    folder: &str,
    backup: &Path,
    as_copy: bool,
) -> Result<String, String> {
    let saves = paths.instance_dir(instance).join("saves");
    let target = if as_copy {
        let date = parse_backup_name(&backup.file_name().unwrap_or_default().to_string_lossy())
            .map(|(d, _)| d.format(" %Y-%m-%d %H-%M").to_string())
            .unwrap_or_default();
        free_folder(&saves, &format!("{folder} (backup{date})"))
    } else {
        let current = saves.join(folder);
        if current.exists() {
            safe.trash_dir(&current).map_err(|e| e.to_string())?;
        }
        folder.to_string()
    };
    extract_world(safe, backup, &saves.join(&target))?;
    Ok(target)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A gzip `level.dat` with the given fields.
    pub fn level_dat(name: &str, last_played: i64, game_type: i32) -> Vec<u8> {
        fn s(out: &mut Vec<u8>, v: &str) {
            out.extend((v.len() as u16).to_be_bytes());
            out.extend(v.as_bytes());
        }
        let mut b = vec![10u8];
        s(&mut b, "");
        b.push(10);
        s(&mut b, "Data");
        // something to skip first: a list of ints
        b.push(9);
        s(&mut b, "Junk");
        b.push(3);
        b.extend(2i32.to_be_bytes());
        b.extend(1i32.to_be_bytes());
        b.extend(2i32.to_be_bytes());
        b.push(8);
        s(&mut b, "LevelName");
        s(&mut b, name);
        b.push(4);
        s(&mut b, "LastPlayed");
        b.extend(last_played.to_be_bytes());
        b.push(3);
        s(&mut b, "GameType");
        b.extend(game_type.to_be_bytes());
        b.push(1);
        s(&mut b, "hardcore");
        b.push(1);
        b.push(10);
        s(&mut b, "Version");
        b.push(8);
        s(&mut b, "Name");
        s(&mut b, "1.21.1");
        b.push(0);
        b.push(0); // end Data
        b.push(0); // end root
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&b).unwrap();
        gz.finish().unwrap()
    }

    pub fn make_world(saves: &Path, folder: &str, name: &str) {
        let d = saves.join(folder);
        std::fs::create_dir_all(d.join("region")).unwrap();
        std::fs::write(d.join("level.dat"), level_dat(name, 1_700_000_000_000, 1)).unwrap();
        std::fs::write(d.join("region/r.0.0.mca"), vec![7u8; 5000]).unwrap();
    }

    #[test]
    fn reads_level_dat() {
        let info = read_level(&level_dat("My World", 1_700_000_000_000, 1)).unwrap();
        assert_eq!(info.name.as_deref(), Some("My World"));
        assert_eq!(info.last_played_ms, Some(1_700_000_000_000));
        assert_eq!(info.game_type, Some(1));
        assert!(info.hardcore);
        assert_eq!(info.version.as_deref(), Some("1.21.1"));
        assert!(read_level(b"garbage").is_none());
        assert!(read_level(&[]).is_none());
    }

    #[test]
    fn list_backup_restore_copy_import() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let paths = LauncherPaths::new(safe.root());
        let saves = paths.instance_dir("A").join("saves");
        make_world(&saves, "w1", "Castle");
        std::fs::create_dir_all(saves.join("not a world")).unwrap();
        let list = list_worlds(&paths.instance_dir("A"));
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Castle");
        assert_eq!(list[0].game_mode, Some(GameMode::Creative));
        assert!(list[0].size >= 5000);

        // manual + auto backups, pruning only touches auto ones
        let manual = backup_world(&paths, &safe, "A", "w1", false).unwrap();
        for _ in 0..3 {
            backup_world(&paths, &safe, "A", "w1", true).unwrap();
        }
        assert_eq!(list_backups(&paths, "A", "w1").len(), 4);
        assert_eq!(prune_auto_backups(&paths, &safe, "A", "w1", 1), 2);
        let left = list_backups(&paths, "A", "w1");
        assert_eq!(left.len(), 2);
        assert!(left.iter().any(|b| b.path == manual.path));

        // auto backup skips unchanged worlds
        assert!(auto_backup(&paths, &safe, "A", 3).unwrap().is_empty());

        // restore as a copy keeps the original
        let copy = restore_backup(&paths, &safe, "A", "w1", &manual.path, true).unwrap();
        assert!(saves.join(&copy).join("region/r.0.0.mca").is_file());
        assert!(saves.join("w1/level.dat").is_file());

        // copy to another instance, then import the backup zip there
        let other = paths.instance_dir("B").join("saves");
        copy_world(&safe, &saves.join("w1"), &other.join("w1")).unwrap();
        let folder = free_folder(&other, "w1");
        assert_eq!(folder, "w1 (2)");
        extract_world(&safe, &manual.path, &other.join(&folder)).unwrap();
        assert_eq!(list_worlds(&paths.instance_dir("B")).len(), 2);
    }

    #[test]
    fn finds_world_in_zip() {
        let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(world_root_in_zip(&n(&["level.dat", "region/a"])).as_deref(), Some(""));
        assert_eq!(world_root_in_zip(&n(&["W/level.dat", "W/DIM1/level.dat"])).as_deref(), Some("W/"));
        assert_eq!(world_root_in_zip(&n(&["__MACOSX/W/level.dat"])), None);
        assert_eq!(world_root_in_zip(&n(&["x/notlevel.dat"])), None);
    }

    #[test]
    fn backup_names_and_sizes() {
        let t = Local.with_ymd_and_hms(2026, 12, 8, 14, 30, 5).unwrap();
        let n = backup_name("My World-2", t, true);
        assert_eq!(n, "My World-2-2026-12-08_14-30-05-auto.zip");
        assert_eq!(parse_backup_name(&n), Some((t, true)));
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024), "5.0 GB");
    }
}
