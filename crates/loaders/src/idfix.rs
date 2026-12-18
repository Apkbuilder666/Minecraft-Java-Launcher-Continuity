//! Block ID clashes in old modded Minecraft (ModLoader era): two mods that
//! want the same block ID stop the game with "Slot 253 is already occupied
//! by FCBlockCrucible@… when adding BlockPhilosiumPalladiumOre@…". Mods
//! that let you change their IDs keep them in config files in the game
//! folder (`BTWConfig.txt`, `config/mod_*.cfg`, …). This finds the setting
//! that holds the clashing ID and moves it to a free one (the old file is
//! kept as a backup), so the game can start again. IDs that clashed before
//! are remembered in `mclaunch-ids.json` and never picked again.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use mclaunch_safety::SafePath;
use serde::{Deserialize, Serialize};

/// A clash read from the game's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clash {
    pub id: u32,
    /// The block already in the slot (class name).
    pub occupant: String,
    /// The block that couldn't be added.
    pub adder: String,
}

/// "Slot 253 is already occupied by FCBlockCrucible@277b6cae when adding
/// BlockPhilosiumPalladiumOre@6ee3e2fa".
pub fn parse_clash(line: &str) -> Option<Clash> {
    let rest = &line[line.find("Slot ")? + 5..];
    let (id, rest) = rest.split_once(" is already occupied by ")?;
    let id: u32 = id.trim().parse().ok()?;
    let (occupant, rest) = rest.split_once(" when adding ")?;
    let class = |s: &str| s.split('@').next().unwrap_or(s).trim().to_string();
    Some(Clash { id, occupant: class(occupant), adder: class(rest) })
}

/// What was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Relative to the game folder.
    pub file: String,
    pub key: String,
    pub from: u32,
    pub to: u32,
}

impl Change {
    pub fn describe(&self) -> String {
        format!("{} in {}: block ID {} → {}", self.key, self.file, self.from, self.to)
    }
}

const STATE_FILE: &str = "mclaunch-ids.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// IDs known to be taken by blocks that can't be moved.
    taken: Vec<u32>,
}

/// Config files mods keep in the game folder: `*.txt`, `*.cfg`,
/// `*.properties` at its top (not logs or ModLoader's own log) and in
/// `config/`.
pub fn config_files(game_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [game_dir.to_path_buf(), game_dir.join("config")] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_lowercase();
            let config_like = [".txt", ".cfg", ".properties"].iter().any(|x| name.ends_with(x))
                && !matches!(name.as_str(), "modloader.txt" | "options.txt" | "servers.txt" | "lastlogin" | "output-client.log")
                && !name.starts_with("crash");
            if p.is_file() && config_like {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// `key=value` / `key: value` lines whose key names an ID (`…ID`, `…Id`,
/// `id…`) and whose value is a number.
fn id_settings(text: &str) -> Vec<(String, u32)> {
    text.lines()
        .filter_map(|l| {
            let t = l.trim();
            if t.starts_with('#') || t.starts_with("//") || t.starts_with('!') {
                return None;
            }
            let (k, v) = t.split_once('=').or_else(|| t.split_once(':'))?;
            let k = k.trim();
            let lk = k.to_ascii_lowercase();
            let id_key = lk.ends_with("id") || lk.contains("id_") || lk.contains("_id") || lk.starts_with("id") || lk.contains("blockid");
            let v: u32 = v.trim().parse().ok()?;
            (id_key && !k.is_empty()).then(|| (k.to_string(), v))
        })
        .collect()
}

/// Every ID number set in the game folder's config files.
pub fn used_ids(game_dir: &Path) -> BTreeSet<u32> {
    config_files(game_dir)
        .iter()
        .filter_map(|f| std::fs::read_to_string(f).ok())
        .flat_map(|t| id_settings(&t).into_iter().map(|(_, v)| v))
        .collect()
}

/// A free block ID: in the clash's range (below 256 for classic block IDs),
/// not set in any config, not vanilla's and not known to be taken.
pub fn free_id(clash_id: u32, used: &BTreeSet<u32>, taken: &BTreeSet<u32>) -> Option<u32> {
    let (lo, hi) = if clash_id < 256 { (140u32, 255u32) } else { (256u32, 4095u32) };
    (lo..=hi).rev().find(|i| !used.contains(i) && !taken.contains(i) && *i != clash_id)
}

/// Move the setting that holds the clashing ID to a free one. `Err` says
/// why it can't be fixed (no mod lets that ID be changed).
pub fn fix(safe: &SafePath, game_dir: &Path, clash: &Clash) -> std::result::Result<Change, String> {
    let state_path = game_dir.join(STATE_FILE);
    let mut state: State = mclaunch_core::read_json(&state_path).unwrap_or_default();
    // the block in the slot can't be moved by us unless a config says so:
    // remember the ID as taken either way
    if !state.taken.contains(&clash.id) {
        state.taken.push(clash.id);
    }
    let taken: BTreeSet<u32> = state.taken.iter().copied().collect();
    let used = used_ids(game_dir);
    let found = config_files(game_dir).into_iter().find_map(|f| {
        let text = std::fs::read_to_string(&f).ok()?;
        let (key, _) = id_settings(&text).into_iter().find(|(_, v)| *v == clash.id)?;
        Some((f, text, key))
    });
    let save_state = |state: &State| {
        if let Ok(json) = serde_json::to_vec_pretty(state) {
            let _ = safe.write(&state_path, &json);
        }
    };
    let Some((file, text, key)) = found else {
        save_state(&state);
        return Err(format!(
            "{} and {} both use block ID {}, and neither mod lets that ID be changed in a config file, so they can't be used together. Turn one of them off.",
            clash.occupant, clash.adder, clash.id
        ));
    };
    let Some(to) = free_id(clash.id, &used, &taken) else {
        save_state(&state);
        return Err(format!("No free block ID is left for {key}"));
    };
    // rewrite just that line
    let mut out = String::with_capacity(text.len());
    let mut done = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        let sep = if t.contains('=') { '=' } else { ':' };
        let matches = !done
            && t.split_once(sep).is_some_and(|(k, v)| k.trim() == key && v.trim().parse::<u32>().ok() == Some(clash.id));
        if matches {
            let (k, _) = line.split_once(sep).unwrap_or((line, ""));
            let end = if line.ends_with("\r\n") { "\r\n" } else if line.ends_with('\n') { "\n" } else { "" };
            out.push_str(&format!("{k}{sep}{to}{end}"));
            done = true;
        } else {
            out.push_str(line);
        }
    }
    // keep the old file, then write the new one (also inside config/,
    // which only takes new files)
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    safe.rename_sibling(&file, &format!("{name}.{stamp}.bak")).map_err(|e| e.to_string())?;
    safe.create_new(&file, out.as_bytes()).map_err(|e| e.to_string())?;
    save_state(&state);
    let rel = file.strip_prefix(game_dir).unwrap_or(&file).to_string_lossy().into_owned();
    Ok(Change { file: rel, key, from: clash.id, to })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_clash() {
        let c = parse_clash("Caused by: java.lang.IllegalArgumentException: Slot 253 is already occupied by FCBlockCrucible@277b6cae when adding BlockPhilosiumPalladiumOre@6ee3e2fa").unwrap();
        assert_eq!(c, Clash { id: 253, occupant: "FCBlockCrucible".into(), adder: "BlockPhilosiumPalladiumOre".into() });
        assert!(parse_clash("Slot machine").is_none());
    }

    #[test]
    fn finds_id_settings() {
        let s = id_settings("// **** Block IDs ****\nfcBlockCrucibleID=253\nfcDisableEndText=1\nsome_id: 40\n# c=1\nname=Bob\n");
        assert_eq!(s, vec![("fcBlockCrucibleID".to_string(), 253), ("some_id".to_string(), 40)]);
    }

    #[test]
    fn moves_the_configurable_id_and_remembers_taken_ones() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let game = safe.root().join("instances/Old");
        std::fs::create_dir_all(game.join("config")).unwrap();
        std::fs::write(game.join("BTWConfig.txt"), "// ids\nfcBlockCrucibleID=253\nfcAnvilID=255\n").unwrap();
        std::fs::write(game.join("config/mod_other.cfg"), "#x\nblockID=254\n").unwrap();
        std::fs::write(game.join("ModLoader.txt"), "blockID=253\n").unwrap();
        let clash = Clash { id: 253, occupant: "FCBlockCrucible".into(), adder: "BlockGaia".into() };
        let c = fix(&safe, &game, &clash).unwrap();
        assert_eq!(c.key, "fcBlockCrucibleID");
        assert_eq!(c.file, "BTWConfig.txt");
        // highest free: 255 and 254 are used, 253 is taken
        assert_eq!(c.to, 252);
        let text = std::fs::read_to_string(game.join("BTWConfig.txt")).unwrap();
        assert_eq!(text, "// ids\nfcBlockCrucibleID=252\nfcAnvilID=255\n");
        assert!(std::fs::read_dir(&game).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("BTWConfig.txt.")), "backup kept");
        // a clash on an ID nothing lets you change: a clear message
        let stuck = Clash { id: 200, occupant: "BlockA".into(), adder: "BlockB".into() };
        let e = fix(&safe, &game, &stuck).unwrap_err();
        assert!(e.contains("BlockA and BlockB both use block ID 200") && e.contains("Turn one of them off"), "{e}");
        // inside config/ (which only takes new files) it works too
        let c2 = fix(&safe, &game, &Clash { id: 254, occupant: "X".into(), adder: "Y".into() }).unwrap();
        assert_eq!((c2.file.as_str(), c2.to), ("config/mod_other.cfg", 251), "253, 252 (now used) and 254 are out; 200 was taken");
        let taken: State = mclaunch_core::read_json(&game.join(STATE_FILE)).unwrap();
        assert_eq!(taken.taken, vec![253, 200, 254]);
    }
}
