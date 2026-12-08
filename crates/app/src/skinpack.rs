//! Play with a skin from the Skins tab.
//!
//! Offline accounts have no skin server, so the game gives the player one of
//! its default skins (picked from the player's UUID). Before launch, mclaunch
//! writes a small resource pack (a texture pack before 1.6) that replaces
//! those default skins with the chosen one, and turns it on in `options.txt`.
//! The arms are adapted to the model (classic or slim) the game picks for the
//! username. Other players without the pack still see the default skin.

use std::io::Write;
use std::path::{Path, PathBuf};

use mclaunch_core::{InstanceConfig, LauncherPaths};
use mclaunch_safety::SafePath;
use sha2::{Digest, Sha256};

use crate::skin::{self, ArmModel, SkinImage};

pub const PACK_PREFIX: &str = "mclaunch-skin-";

/// The texture system of a Minecraft version, decided by its release date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Era {
    /// Before Alpha 1.2.2: no texture packs.
    Unsupported,
    /// Alpha 1.2.2 – 1.5.2: texture packs, `mob/char.png` (64×32).
    TexturePack,
    /// 1.6 – 1.7.10: resource packs, `textures/entity/steve.png` (64×32).
    Legacy,
    /// 1.8 – 1.12.2: steve/alex 64×64, `resourcePacks:["x.zip"]`.
    Classic,
    /// 1.13 – 1.19.2: as above, but `file/` pack ids.
    Modern,
    /// 1.19.3+: nine default skins, each in slim and wide.
    NineSkins,
}

pub fn era_for(release_time: &str) -> Era {
    let t = release_time.get(..10).unwrap_or(release_time);
    if t < "2010-11-10" {
        Era::Unsupported
    } else if t < "2013-07-01" {
        Era::TexturePack
    } else if t < "2014-09-02" {
        Era::Legacy
    } else if t < "2018-07-18" {
        Era::Classic
    } else if t < "2022-12-07" {
        Era::Modern
    } else {
        Era::NineSkins
    }
}

/// Java's `UUID.hashCode()` for a UUID string.
fn java_uuid_hash(uuid: &str) -> i32 {
    let hex: String = uuid.chars().filter(|c| *c != '-').collect();
    let msb = u64::from_str_radix(hex.get(..16).unwrap_or("0"), 16).unwrap_or(0);
    let lsb = u64::from_str_radix(hex.get(16..32).unwrap_or("0"), 16).unwrap_or(0);
    let hilo = msb ^ lsb;
    ((hilo >> 32) as u32 ^ hilo as u32) as i32
}

/// The arm model of the default skin the game gives `username`.
pub fn default_model(era: Era, username: &str) -> ArmModel {
    let h = java_uuid_hash(&mclaunch_core::offline::offline_uuid(username));
    match era {
        Era::Unsupported | Era::TexturePack | Era::Legacy => ArmModel::Classic,
        Era::Classic | Era::Modern => {
            if h & 1 == 1 {
                ArmModel::Slim
            } else {
                ArmModel::Classic
            }
        }
        // 18 skins, the 9 slim ones first
        Era::NineSkins => {
            if h.rem_euclid(18) < 9 {
                ArmModel::Slim
            } else {
                ArmModel::Classic
            }
        }
    }
}

/// `pack_version` / `world_version` from the client jar's `version.json`
/// (1.14+).
fn jar_versions(jar: &Path) -> (Option<u32>, Option<u32>) {
    let Ok(Some(bytes)) = mclaunch_loaders::read_zip_entry(jar, "version.json") else {
        return (None, None);
    };
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return (None, None);
    };
    let pack = match &v["pack_version"] {
        serde_json::Value::Number(n) => n.as_u64(),
        obj => obj["resource"]
            .as_u64()
            .or_else(|| obj["resource_major"].as_u64()),
    }
    .map(|n| n as u32);
    let world = v["world_version"].as_u64().map(|n| n as u32);
    (pack, world)
}

fn pack_format_fallback(release_time: &str) -> u32 {
    let t = release_time.get(..10).unwrap_or(release_time);
    if t < "2016-02-29" {
        1
    } else if t < "2016-11-14" {
        2
    } else if t < "2018-07-18" {
        3
    } else {
        4
    }
}

fn mcmeta(format: u32) -> String {
    let desc = "Your skin from mclaunch";
    if format >= 65 {
        format!(
            "{{\"pack\":{{\"description\":\"{desc}\",\"pack_format\":{format},\"min_format\":{format},\"max_format\":{format}}}}}"
        )
    } else {
        format!("{{\"pack\":{{\"description\":\"{desc}\",\"pack_format\":{format}}}}}")
    }
}

const NINE: [&str; 9] = ["alex", "ari", "efe", "kai", "makena", "noor", "steve", "sunny", "zuri"];

/// Elytra textures before and after 1.21.2.
const ELYTRA_PATHS: [&str; 2] = [
    "assets/minecraft/textures/entity/elytra.png",
    "assets/minecraft/textures/entity/equipment/wings/elytra.png",
];

/// Does this version have elytra (1.9, released 2016-02-29, and newer)?
pub fn has_elytra(release_time: &str) -> bool {
    release_time.get(..10).unwrap_or(release_time) >= "2016-02-29"
}

/// Build the pack zip in memory: the skin (if any) and the elytra texture
/// (if any, from a cape).
fn build_pack(era: Era, format: u32, png: Option<&[u8]>, elytra: Option<&[u8]>) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default();
    let mut put = |name: &str, data: &[u8]| {
        z.start_file(name, opts).expect("zip in memory");
        z.write_all(data).expect("zip in memory");
    };
    match era {
        Era::TexturePack => put("pack.txt", b"Your skin from mclaunch"),
        Era::Unsupported => {}
        _ => put("pack.mcmeta", mcmeta(format).as_bytes()),
    }
    if let Some(png) = png {
        match era {
            Era::TexturePack => put("mob/char.png", png),
            Era::Legacy => put("assets/minecraft/textures/entity/steve.png", png),
            Era::Classic | Era::Modern => {
                put("assets/minecraft/textures/entity/steve.png", png);
                put("assets/minecraft/textures/entity/alex.png", png);
            }
            Era::NineSkins => {
                for n in NINE {
                    put(&format!("assets/minecraft/textures/entity/player/wide/{n}.png"), png);
                    put(&format!("assets/minecraft/textures/entity/player/slim/{n}.png"), png);
                }
            }
            Era::Unsupported => {}
        }
    }
    if let Some(e) = elytra.filter(|_| matches!(era, Era::Classic | Era::Modern | Era::NineSkins)) {
        for path in ELYTRA_PATHS {
            put(path, e);
        }
    }
    z.finish().expect("zip in memory").into_inner()
}

/// Parse the JSON list of a `resourcePacks:` line.
fn parse_list(v: &str) -> Vec<String> {
    serde_json::from_str::<Vec<String>>(v.trim()).unwrap_or_default()
}

fn is_ours(entry: &str) -> bool {
    entry.trim_start_matches("file/").starts_with(PACK_PREFIX)
}

/// Return `options.txt` with our pack switched on (`Some`) or off (`None`).
pub fn update_options(text: &str, era: Era, pack: Option<&str>, data_version: Option<u32>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    match era {
        Era::TexturePack => {
            let value = pack.map(str::to_string);
            let pos = lines.iter().position(|l| l.starts_with("skin:"));
            match (pos, value) {
                (Some(i), Some(v)) => lines[i] = format!("skin:{v}"),
                (None, Some(v)) => lines.push(format!("skin:{v}")),
                (Some(i), None) => {
                    if is_ours(lines[i].trim_start_matches("skin:")) {
                        lines[i] = "skin:Default".into();
                    }
                }
                (None, None) => {}
            }
        }
        Era::Unsupported => {}
        _ => {
            let file_ids = matches!(era, Era::Modern | Era::NineSkins);
            let pos = lines.iter().position(|l| l.starts_with("resourcePacks:"));
            let mut list = pos
                .map(|i| parse_list(lines[i].trim_start_matches("resourcePacks:")))
                .unwrap_or_else(|| if file_ids { vec!["vanilla".into()] } else { Vec::new() });
            list.retain(|e| !is_ours(e));
            if let Some(p) = pack {
                if file_ids && !list.iter().any(|e| e == "vanilla") {
                    list.insert(0, "vanilla".into());
                }
                // last = highest priority
                list.push(if file_ids { format!("file/{p}") } else { p.to_string() });
            }
            let line = format!(
                "resourcePacks:{}",
                serde_json::to_string(&list).unwrap_or_else(|_| "[]".into())
            );
            match pos {
                Some(i) => lines[i] = line,
                None => lines.push(line),
            }
            // the same list of "incompatible" packs must not hold ours
            if let Some(i) = lines.iter().position(|l| l.starts_with("incompatibleResourcePacks:")) {
                let mut inc = parse_list(lines[i].trim_start_matches("incompatibleResourcePacks:"));
                inc.retain(|e| !is_ours(e));
                lines[i] = format!(
                    "incompatibleResourcePacks:{}",
                    serde_json::to_string(&inc).unwrap_or_else(|_| "[]".into())
                );
            }
        }
    }
    // A new options.txt needs the data version, or the game "upgrades" it
    // as if it came from a very old release.
    if text.trim().is_empty() {
        if let Some(dv) = data_version {
            lines.insert(0, format!("version:{dv}"));
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Turn the chosen skin on (or, with `None`, off) for an instance. Returns a
/// note for the launch log.
pub fn apply(
    paths: &LauncherPaths,
    safe: &SafePath,
    inst: &InstanceConfig,
    username: &str,
    chosen: Option<(&str, &SkinImage, ArmModel)>,
    cape: Option<(&str, &SkinImage)>,
) -> Result<Option<String>, String> {
    let vanilla = mclaunch_core::version::load_resolved(paths, &inst.mc_version)
        .map_err(|e| e.to_string())?;
    let release = vanilla.merged.release_time.clone().unwrap_or_default();
    let era = era_for(&release);
    let dir = inst.dir(paths);
    let folder = if era == Era::TexturePack { "texturepacks" } else { "resourcepacks" };
    let pack_dir = dir.join(folder);
    let options_path = dir.join("options.txt");
    let options = std::fs::read_to_string(&options_path).unwrap_or_default();
    let (jar_format, data_version) = jar_versions(&paths.version_jar(&inst.mc_version));

    let cape = cape.filter(|_| has_elytra(&release));
    if chosen.is_none() && cape.is_none() {
        if options.contains(PACK_PREFIX) {
            let text = update_options(&options, era, None, data_version);
            safe.write(&options_path, text.as_bytes()).map_err(|e| e.to_string())?;
        }
        remove_old_packs(safe, &pack_dir, None);
        return Ok(None);
    }
    if era == Era::Unsupported {
        return Ok(Some(format!(
            "Skins can't be applied to Minecraft {}: it is older than texture packs",
            inst.mc_version
        )));
    }
    // the skin texture as this version needs it
    let model = default_model(era, username);
    let png = chosen.map(|(_, image, arms)| match era {
        Era::TexturePack | Era::Legacy => {
            let classic = skin::convert_arms(image, arms, ArmModel::Classic);
            classic.to_legacy().encode_png()
        }
        _ => skin::convert_arms(image, arms, model).encode_png(),
    });
    let elytra = cape.map(|(_, img)| img.encode_png());
    let format = jar_format.unwrap_or_else(|| pack_format_fallback(&release));
    let bytes = build_pack(era, format, png.as_deref(), elytra.as_deref());
    let hash = hex_short(&bytes);
    let file = format!("{PACK_PREFIX}{hash}.zip");
    let path = pack_dir.join(&file);
    safe.create_dir_all(&pack_dir).map_err(|e| e.to_string())?;
    if !path.is_file() {
        safe.create_new(&path, &bytes).map_err(|e| e.to_string())?;
    }
    remove_old_packs(safe, &pack_dir, Some(&file));
    let text = update_options(&options, era, Some(&file), data_version);
    safe.write(&options_path, text.as_bytes()).map_err(|e| e.to_string())?;
    let cape_note = cape
        .map(|(n, _)| format!(" Your elytra wears the cape \"{n}\"."))
        .unwrap_or_default();
    let Some((name, _, arms)) = chosen else {
        return Ok(Some(format!(
            "Your elytra wears the cape \"{}\" (only you see it).",
            cape.map(|c| c.0).unwrap_or_default()
        )));
    };
    let adapted = if !matches!(era, Era::TexturePack | Era::Legacy) && model != arms {
        format!(
            " (the game uses {} arms for \"{username}\", so the arms were adapted)",
            if model == ArmModel::Slim { "slim" } else { "classic" }
        )
    } else {
        String::new()
    };
    Ok(Some(format!(
        "Playing with skin \"{name}\"{adapted}. Only you see it: other players see a default skin.{cape_note}"
    )))
}

fn hex_short(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().take(5).map(|b| format!("{b:02x}")).collect()
}

/// Move earlier skin packs to the recycle bin (never other packs).
fn remove_old_packs(safe: &SafePath, dir: &Path, keep: Option<&str>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let old: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with(PACK_PREFIX) && n.ends_with(".zip") && Some(n.as_ref()) != keep
                })
        })
        .collect();
    for p in old {
        if let Err(e) = safe.trash_file(&p) {
            tracing::debug!(error = %e, "could not remove old skin pack");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elytra_versions() {
        assert!(!has_elytra("2015-12-09T15:04:46+00:00")); // 1.8.9
        assert!(has_elytra("2016-02-29T13:49:54+00:00")); // 1.9
        assert!(has_elytra("2024-08-08T12:24:45+00:00"));
    }

    #[test]
    fn eras() {
        assert_eq!(era_for("2010-09-10T00:00:00+00:00"), Era::Unsupported);
        assert_eq!(era_for("2011-01-13T22:00:00+00:00"), Era::TexturePack); // b1.2
        assert_eq!(era_for("2013-03-13T00:00:00+00:00"), Era::TexturePack); // 1.5.1
        assert_eq!(era_for("2013-07-01T00:00:00+00:00"), Era::Legacy); // 1.6.1
        assert_eq!(era_for("2015-12-09T00:00:00+00:00"), Era::Classic); // 1.8.9
        assert_eq!(era_for("2018-07-18T15:11:46+00:00"), Era::Modern); // 1.13
        assert_eq!(era_for("2022-12-07T08:17:18+00:00"), Era::NineSkins); // 1.19.3
    }

    #[test]
    fn uuid_hash_matches_java() {
        // java.util.UUID.fromString("00000000-0000-0001-0000-000000000002").hashCode() == 3
        assert_eq!(java_uuid_hash("00000000-0000-0001-0000-000000000002"), 3);
        // ("ffffffff-ffff-ffff-0000-000000000000").hashCode() == 0
        assert_eq!(java_uuid_hash("ffffffff-ffff-ffff-0000-000000000000"), 0);
        assert_eq!(java_uuid_hash("80000000-0000-0000-0000-000000000000"), i32::MIN);
    }

    #[test]
    fn options_lines() {
        let modern = update_options("fov:0.0\nresourcePacks:[\"vanilla\",\"file/Faithful.zip\"]\n", Era::Modern, Some("mclaunch-skin-ab.zip"), None);
        assert!(modern.contains(r#"resourcePacks:["vanilla","file/Faithful.zip","file/mclaunch-skin-ab.zip"]"#), "{modern}");
        assert!(modern.starts_with("fov:0.0\n"));
        // switching skins replaces our entry only
        let again = update_options(&modern, Era::Modern, Some("mclaunch-skin-cd.zip"), None);
        assert!(again.contains(r#"["vanilla","file/Faithful.zip","file/mclaunch-skin-cd.zip"]"#), "{again}");
        let off = update_options(&again, Era::Modern, None, None);
        assert!(off.contains(r#"resourcePacks:["vanilla","file/Faithful.zip"]"#), "{off}");
        // brand new options.txt
        let fresh = update_options("", Era::NineSkins, Some("mclaunch-skin-ab.zip"), Some(3955));
        assert_eq!(fresh, "version:3955\nresourcePacks:[\"vanilla\",\"file/mclaunch-skin-ab.zip\"]\n");
        let classic = update_options("", Era::Classic, Some("mclaunch-skin-ab.zip"), None);
        assert_eq!(classic, "resourcePacks:[\"mclaunch-skin-ab.zip\"]\n");
        let tp = update_options("skin:Default\n", Era::TexturePack, Some("mclaunch-skin-ab.zip"), None);
        assert_eq!(tp, "skin:mclaunch-skin-ab.zip\n");
        let tp_off = update_options(&tp, Era::TexturePack, None, None);
        assert_eq!(tp_off, "skin:Default\n");
        let inc = update_options(
            "resourcePacks:[\"file/mclaunch-skin-x.zip\"]\nincompatibleResourcePacks:[\"file/mclaunch-skin-x.zip\"]\n",
            Era::Modern,
            Some("mclaunch-skin-y.zip"),
            None,
        );
        assert!(inc.contains("incompatibleResourcePacks:[]"), "{inc}");
    }

    #[test]
    fn pack_contents() {
        let png = skin::starter(false, ArmModel::Classic).encode_png();
        let bytes = build_pack(Era::NineSkins, 46, Some(&png), None);
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("p.zip");
        std::fs::write(&p, &bytes).unwrap();
        let names = mclaunch_loaders::zip_entry_names(&p).unwrap();
        assert_eq!(names.len(), 19);
        assert!(names.contains(&"assets/minecraft/textures/entity/player/slim/steve.png".to_string()));
        let meta = mclaunch_loaders::read_zip_entry(&p, "pack.mcmeta").unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&meta).unwrap();
        assert_eq!(v["pack"]["pack_format"], 46);
        let new: serde_json::Value = serde_json::from_str(&mcmeta(69)).unwrap();
        assert_eq!(new["pack"]["min_format"], 69);
        let tp = build_pack(Era::TexturePack, 1, Some(&png), Some(&png));
        std::fs::write(&p, &tp).unwrap();
        let names = mclaunch_loaders::zip_entry_names(&p).unwrap();
        assert!(names.contains(&"mob/char.png".to_string()));
        assert_eq!(names.len(), 2, "no elytra before 1.9: {names:?}");
        // a cape alone: pack with only the elytra textures
        let cape_png = crate::cape::templates().remove(0).1.encode_png();
        let only = build_pack(Era::Modern, 15, None, Some(&cape_png));
        std::fs::write(&p, &only).unwrap();
        let mut names = mclaunch_loaders::zip_entry_names(&p).unwrap();
        names.sort();
        assert_eq!(
            names,
            [
                "assets/minecraft/textures/entity/elytra.png",
                "assets/minecraft/textures/entity/equipment/wings/elytra.png",
                "pack.mcmeta"
            ]
        );
    }

    #[test]
    fn default_models_are_stable() {
        // 1.7 and older are always classic
        assert_eq!(default_model(Era::Legacy, "Alex"), ArmModel::Classic);
        // some names get slim, some classic, in both newer eras
        let names = ["Steve", "Alex", "Notch", "jeb_", "Dinnerbone", "Tester", "abc", "Player1"];
        for era in [Era::Classic, Era::NineSkins] {
            let slim = names.iter().filter(|n| default_model(era, n) == ArmModel::Slim).count();
            assert!(slim > 0 && slim < names.len(), "{era:?}");
        }
    }

    /// Needs `MCLAUNCH_IT_ROOT` with versions/1.21.1 and versions/1.8.9
    /// (json + jar) from Mojang.
    #[test]
    #[ignore]
    fn apply_with_real_jars() {
        let Some(root) = std::env::var_os("MCLAUNCH_IT_ROOT") else { return };
        let src = mclaunch_core::LauncherPaths::new(PathBuf::from(root));
        let dir = tempfile::tempdir().unwrap();
        let paths = mclaunch_core::LauncherPaths::new(dir.path().to_path_buf());
        let safe = SafePath::new(dir.path()).unwrap();
        let img = skin::starter(false, ArmModel::Slim);
        for (mc, pack_format, era_file) in [
            ("1.21.1", 34, "assets/minecraft/textures/entity/player/wide/steve.png"),
            ("1.8.9", 1, "assets/minecraft/textures/entity/alex.png"),
        ] {
            std::fs::create_dir_all(paths.version_dir(mc)).unwrap();
            std::fs::copy(src.version_json(mc), paths.version_json(mc)).unwrap();
            std::fs::copy(src.version_jar(mc), paths.version_jar(mc)).unwrap();
            let inst = InstanceConfig {
                name: format!("t{mc}"),
                version_id: mc.into(),
                mc_version: mc.into(),
                ..Default::default()
            };
            inst.save(&paths, &safe).unwrap();
            let cape_img = crate::cape::templates().remove(0).1;
            let note = apply(&paths, &safe, &inst, "Tester", Some(("Mine", &img, ArmModel::Slim)), Some(("Red", &cape_img))).unwrap();
            println!("{mc}: {note:?}");
            let idir = inst.dir(&paths);
            let options = std::fs::read_to_string(idir.join("options.txt")).unwrap();
            println!("{options}");
            let pack = std::fs::read_dir(idir.join("resourcepacks"))
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| p.to_string_lossy().contains(PACK_PREFIX))
                .unwrap();
            let meta: serde_json::Value = serde_json::from_slice(
                &mclaunch_loaders::read_zip_entry(&pack, "pack.mcmeta").unwrap().unwrap(),
            )
            .unwrap();
            assert_eq!(meta["pack"]["pack_format"], pack_format, "{mc}");
            let elytra = mclaunch_loaders::read_zip_entry(&pack, ELYTRA_PATHS[0]).unwrap();
            assert_eq!(elytra.is_some(), mc == "1.21.1", "elytra only for 1.9+: {mc}");
            if mc == "1.21.1" {
                assert!(note.as_deref().unwrap().contains("elytra"));
            }
            let png = mclaunch_loaders::read_zip_entry(&pack, era_file).unwrap().unwrap();
            let decoded = SkinImage::decode_png(&png).unwrap();
            assert!(!decoded.is_legacy());
            if mc == "1.21.1" {
                assert!(options.starts_with("version:3955\n"), "{options}");
            }
            // switching back to the default skin removes it from options
            apply(&paths, &safe, &inst, "Tester", None, None).unwrap();
            let off = std::fs::read_to_string(idir.join("options.txt")).unwrap();
            assert!(!off.contains(PACK_PREFIX), "{off}");
        }
    }
}
