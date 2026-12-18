//! Game modes for new worlds (servers and new instances): plain settings
//! (Survival, Creative, Hardcore, Peaceful), world types (Superflat,
//! Amplified, Large biomes) and void worlds built by a small data pack the
//! launcher writes (Void). OneBlock, Skyblock and the other community modes
//! use content from Modrinth/CurseForge (`mclaunch_loaders::community`).
//!
//! The data pack (`world/datapacks/mclaunch-<mode>/`) works from Minecraft
//! 1.20 to the newest versions: its `pack.mcmeta` carries every format field
//! (`pack_format`, `supported_formats`, `min_format`/`max_format`), its
//! functions sit in both `function/` and `functions/`, and the one game
//! rule whose name changed (`spawnRadius` → `respawn_radius` in 1.21.11) is
//! written for the version used. The world itself is set up once the spawn
//! chunk is loaded (it is force-loaded), so it also works where spawn chunks
//! aren't kept loaded.

use std::path::Path;

use mclaunch_safety::SafePath;
use serde::{Deserialize, Serialize};

use crate::properties::ServerProperties;
use crate::{Result, ServerError};

/// Minecraft 1.20 (the oldest version the data pack works with).
pub const DATAPACK_FROM: &str = "2023-06-02";
/// 1.21.11 renamed `spawnRadius` to `respawn_radius`.
const RESPAWN_RADIUS_FROM: &str = "2025-12-09";
/// 1.19 namespaced the world types (`minecraft:flat`).
const NAMESPACED_TYPES_FROM: &str = "2022-06-07";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum GameMode {
    #[default]
    Survival,
    Creative,
    Hardcore,
    Peaceful,
    Superflat,
    Amplified,
    LargeBiomes,
    Void,
}

impl GameMode {
    pub const ALL: [GameMode; 8] = [
        GameMode::Survival,
        GameMode::Creative,
        GameMode::Hardcore,
        GameMode::Peaceful,
        GameMode::Void,
        GameMode::Superflat,
        GameMode::Amplified,
        GameMode::LargeBiomes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            GameMode::Survival => "Survival",
            GameMode::Creative => "Creative",
            GameMode::Hardcore => "Hardcore",
            GameMode::Peaceful => "Peaceful",
            GameMode::Superflat => "Superflat",
            GameMode::Amplified => "Amplified",
            GameMode::LargeBiomes => "Large biomes",
            GameMode::Void => "Void",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            GameMode::Survival => "⛏",
            GameMode::Creative => "🎨",
            GameMode::Hardcore => "💀",
            GameMode::Peaceful => "🌼",
            GameMode::Superflat => "➖",
            GameMode::Amplified => "🗻",
            GameMode::LargeBiomes => "🗺",
            GameMode::Void => "⬛",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            GameMode::Survival => "The normal game: gather, build, survive the night.",
            GameMode::Creative => "Unlimited blocks, flying, no damage.",
            GameMode::Hardcore => "Survival on hard with one life: dying ends the world.",
            GameMode::Peaceful => "Survival without hostile mobs.",
            GameMode::Superflat => "A completely flat world, great for building.",
            GameMode::Amplified => "Huge mountains and deep valleys (needs a strong computer).",
            GameMode::LargeBiomes => "Biomes sixteen times bigger than normal.",
            GameMode::Void => "Nothing but a small stone platform in the void.",
        }
    }

    /// Built by the launcher's data pack (void worlds).
    pub fn uses_datapack(self) -> bool {
        matches!(self, GameMode::Void)
    }

    /// Can a world of this Minecraft version (by its release time) use it?
    pub fn available(self, release_time: &str) -> std::result::Result<(), String> {
        let day = release_time.get(..10).unwrap_or(release_time);
        let from = match self {
            GameMode::Void => ("1.20", DATAPACK_FROM),
            GameMode::Amplified => ("1.7.2", "2013-10-25"),
            GameMode::LargeBiomes => ("1.3", "2012-08-01"),
            GameMode::Superflat => ("1.1", "2012-01-12"),
            _ => return Ok(()),
        };
        if day.is_empty() || day >= from.1 {
            Ok(())
        } else {
            Err(format!("{} needs Minecraft {} or newer", self.label(), from.0))
        }
    }

    fn pack_name(self) -> String {
        format!("mclaunch-{}", self.label().to_lowercase().replace(' ', "-"))
    }
}

/// Set `server.properties` for a game mode. `release_time` is the Minecraft
/// version's release time (the world type names changed in 1.19).
pub fn apply(props: &mut ServerProperties, mode: GameMode, release_time: &str) {
    let day = release_time.get(..10).unwrap_or(release_time);
    let namespaced = day.is_empty() || day >= NAMESPACED_TYPES_FROM;
    let level_type = |name: &str, legacy: &str| if namespaced { format!("minecraft:{name}") } else { legacy.to_string() };
    match mode {
        GameMode::Survival => props.set("gamemode", "survival"),
        GameMode::Creative => props.set("gamemode", "creative"),
        GameMode::Hardcore => {
            props.set("gamemode", "survival");
            props.set("hardcore", "true");
            props.set("difficulty", "hard");
        }
        GameMode::Peaceful => {
            props.set("gamemode", "survival");
            props.set("difficulty", "peaceful");
        }
        GameMode::Superflat => props.set("level-type", &level_type("flat", "flat")),
        GameMode::Amplified => props.set("level-type", &level_type("amplified", "amplified")),
        GameMode::LargeBiomes => props.set("level-type", &level_type("large_biomes", "largeBiomes")),
        GameMode::Void => {
            // nothing but air; the data pack builds the start
            let biome = "minecraft:the_void";
            props.set("level-type", "minecraft:flat");
            props.set(
                "generator-settings",
                &format!(r#"{{"layers":[{{"block":"minecraft:air","height":1}}],"biome":"{biome}"}}"#),
            );
            props.set("generate-structures", "false");
            // players must be able to break the block at spawn
            props.set("spawn-protection", "0");
        }
    }
}

// ------------------------------------------------------------- data pack

/// The data pack's files for a game mode (`(path, contents)`), for the
/// Minecraft version released at `release_time`. Empty when the mode needs
/// no data pack.
pub fn datapack_files(mode: GameMode, release_time: &str) -> Vec<(String, String)> {
    if !mode.uses_datapack() {
        return Vec::new();
    }
    let day = release_time.get(..10).unwrap_or(release_time);
    let mut functions: Vec<(&str, String)> = Vec::new();
    functions.push(("load", "scoreboard objectives add mclaunch dummy\nforceload add 0 0\n".into()));
    // the game rule that keeps new players at the spawn point, by its name
    // in this version
    let radius = if !day.is_empty() && day >= RESPAWN_RADIUS_FROM { "respawn_radius" } else { "spawnRadius" };
    functions.push(("rules", format!("gamerule {radius} 0\n")));
    let tick = String::from("execute unless score #setup mclaunch matches 1 if loaded 0 64 0 run function mclaunch:setup\n");
    let setup = "setworldspawn 0 64 0\nfill -1 63 -1 1 63 1 minecraft:stone\nforceload remove 0 0\nscoreboard players set #setup mclaunch 1\n".to_string();
    functions.push(("tick", tick));
    functions.push(("setup", setup));
    let mut files = Vec::new();
    let mcmeta = serde_json::json!({
        "pack": {
            "description": format!("mclaunch: {} world", mode.label()),
            "pack_format": 15,
            "supported_formats": [15, 1000],
            "min_format": 15,
            "max_format": 1000,
        }
    });
    files.push(("pack.mcmeta".to_string(), serde_json::to_string_pretty(&mcmeta).unwrap_or_default()));
    let tag = |values: serde_json::Value| serde_json::to_string_pretty(&serde_json::json!({ "values": values })).unwrap_or_default();
    // the folder names changed in 1.21 (function, tags/function): both
    for dir in ["function", "functions"] {
        for (name, body) in &functions {
            files.push((format!("data/mclaunch/{dir}/{name}.mcfunction"), body.clone()));
        }
        files.push((
            format!("data/minecraft/tags/{dir}/load.json"),
            tag(serde_json::json!(["mclaunch:load", {"id": "mclaunch:rules", "required": false}])),
        ));
        files.push((format!("data/minecraft/tags/{dir}/tick.json"), tag(serde_json::json!(["mclaunch:tick"]))));
    }
    files
}

/// Write the game mode's data pack into `world_dir/datapacks/` (before the
/// world's first start, so it is turned on when the world is made).
/// Returns the pack's folder name, or `None` when the mode needs none.
pub fn write_datapack(safe: &SafePath, world_dir: &Path, mode: GameMode, release_time: &str) -> Result<Option<String>> {
    let files = datapack_files(mode, release_time);
    if files.is_empty() {
        return Ok(None);
    }
    let name = mode.pack_name();
    let root = world_dir.join("datapacks").join(&name);
    for (rel, body) in files {
        let path = root.join(&rel);
        if let Some(parent) = path.parent() {
            safe.create_dir_all(parent)?;
        }
        match safe.create_new(&path, body.as_bytes()) {
            Ok(()) => {}
            Err(mclaunch_safety::SafetyError::AlreadyExists(_)) => {
                return Err(ServerError::Failed(format!("{} already has a {name} data pack", world_dir.display())))
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1_20_1: &str = "2023-06-12T13:25:51+00:00";
    const V1_18_2: &str = "2022-02-28T10:42:45+00:00";
    const V1_21_11: &str = "2025-12-09T12:23:30+00:00";

    #[test]
    fn modes_set_the_right_properties() {
        let mut p = ServerProperties::with_defaults();
        apply(&mut p, GameMode::Hardcore, V1_20_1);
        assert_eq!(p.get("hardcore"), Some("true"));
        assert_eq!(p.get("difficulty"), Some("hard"));
        let mut p = ServerProperties::with_defaults();
        apply(&mut p, GameMode::Superflat, V1_20_1);
        assert_eq!(p.get("level-type"), Some("minecraft:flat"));
        let mut p = ServerProperties::with_defaults();
        apply(&mut p, GameMode::LargeBiomes, V1_18_2);
        assert_eq!(p.get("level-type"), Some("largeBiomes"), "old names before 1.19");
        let mut p = ServerProperties::with_defaults();
        apply(&mut p, GameMode::Void, V1_20_1);
        assert_eq!(p.get("level-type"), Some("minecraft:flat"));
        assert_eq!(p.get("spawn-protection"), Some("0"));
        assert!(p.to_text().contains(r#"generator-settings={"layers":[{"block":"minecraft:air","height":1}],"biome":"minecraft:the_void"}"#));
    }

    #[test]
    fn availability_by_version() {
        assert!(GameMode::Void.available(V1_20_1).is_ok());
        assert_eq!(GameMode::Void.available(V1_18_2).unwrap_err(), "Void needs Minecraft 1.20 or newer");
        assert!(GameMode::Survival.available("2010-01-01").is_ok());
        assert!(GameMode::Amplified.available("2013-09-01").is_err());
        // the built-in OneBlock and Skyblock are gone: those are community modes now
        assert!(!GameMode::ALL.iter().any(|m| m.label() == "OneBlock" || m.label() == "Skyblock"));
    }

    #[test]
    fn datapack_has_every_format_field_and_both_folder_layouts() {
        let files = datapack_files(GameMode::Void, V1_20_1);
        let get = |p: &str| files.iter().find(|(n, _)| n == p).map(|(_, b)| b.clone());
        let meta: serde_json::Value = serde_json::from_str(&get("pack.mcmeta").unwrap()).unwrap();
        assert_eq!(meta["pack"]["pack_format"], 15);
        assert_eq!(meta["pack"]["min_format"], 15);
        assert_eq!(meta["pack"]["supported_formats"][0], 15);
        for dir in ["function", "functions"] {
            assert!(get(&format!("data/mclaunch/{dir}/setup.mcfunction")).unwrap().contains("fill -1 63 -1 1 63 1 minecraft:stone"));
            assert!(get(&format!("data/minecraft/tags/{dir}/load.json")).unwrap().contains("mclaunch:load"));
        }
        assert_eq!(get("data/mclaunch/function/rules.mcfunction").unwrap(), "gamerule spawnRadius 0\n");
        let new = datapack_files(GameMode::Void, V1_21_11);
        assert!(new.iter().any(|(n, b)| n == "data/mclaunch/function/rules.mcfunction" && b == "gamerule respawn_radius 0\n"));
        assert!(datapack_files(GameMode::Survival, V1_20_1).is_empty());
    }

    #[test]
    fn writes_the_pack_once() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let world = safe.root().join("servers/S/world");
        assert_eq!(write_datapack(&safe, &world, GameMode::Void, V1_20_1).unwrap().as_deref(), Some("mclaunch-void"));
        assert!(world.join("datapacks/mclaunch-void/pack.mcmeta").is_file());
        assert!(write_datapack(&safe, &world, GameMode::Void, V1_20_1).is_err(), "never overwritten");
        assert_eq!(write_datapack(&safe, &world, GameMode::Creative, V1_20_1).unwrap(), None);
    }
}
