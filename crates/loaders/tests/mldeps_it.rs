//! ModLoader dependency finder against real old mods downloaded from
//! Modrinth. Network; ignored by default:
//! `cargo test -p mclaunch-loaders --test mldeps_it -- --ignored`

use mclaunch_core::LauncherPaths;
use mclaunch_download::{Http, Installer};
use mclaunch_loaders::mldeps::{self, Status};
use mclaunch_loaders::Loaders;
use mclaunch_safety::SafePath;

/// (Modrinth project, file name contains) for real ModLoader mods.
const MODS: &[(&str, &str)] = &[
    ("aether", "Aether"),
    ("ee1", "ee-v6.22"),
    ("computercraft", "ComputerCraftServer1.32"),
    ("block-helper", "BlockHelper-1.2.3"),
    ("spawn-eggs", "SpawnEggs"),
    ("agenta", "agenta-1.9.1"),
    ("mouse-tweaks", "ModLoader-mcb1.7.3"),
    ("sprint-on-ctrl", "SprintMod"),
];

#[tokio::test]
#[ignore = "network"]
async fn finds_the_libraries_real_modloader_mods_need() {
    let d = tempfile::tempdir().unwrap();
    let safe = SafePath::new(d.path()).unwrap();
    let paths = LauncherPaths::new(safe.root());
    paths.ensure_layout().unwrap();
    let l = Loaders::new(Installer::new(paths.clone(), safe.clone(), Http::new(false).unwrap(), 8));
    let mods = d.path().join("mods");
    std::fs::create_dir_all(&mods).unwrap();
    let client = l.http().client().clone();
    for (project, name) in MODS {
        let versions: serde_json::Value = client
            .get(format!("https://api.modrinth.com/v2/project/{project}/version?loaders=%5B%22modloader%22%5D"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let file = versions
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|v| v["files"].as_array().cloned().unwrap_or_default())
            .find(|f| f["filename"].as_str().is_some_and(|n| n.contains(name)))
            .unwrap_or_else(|| panic!("{project}: no file with {name}"));
        let bytes = client.get(file["url"].as_str().unwrap()).send().await.unwrap().bytes().await.unwrap();
        std::fs::write(mods.join(file["filename"].as_str().unwrap()), &bytes).unwrap();
    }
    let found = mldeps::scan_folder(&l, None, &mods).await.unwrap();
    for f in &found {
        println!("== {} {:?} jar_mod={} wrapper={:?}", f.file, f.identified.as_ref().map(|i| &i.title), f.jar_mod, f.wrapper);
        for n in &f.needs {
            println!("   {:?} {} optional={} {:?}", n.status, n.library.name, n.optional, n.evidence);
        }
    }
    let get = |part: &str| found.iter().find(|f| f.file.contains(part)).unwrap_or_else(|| panic!("{part}"));
    let status = |part: &str, lib: &str| get(part).needs.iter().find(|n| n.library.id == lib).map(|n| (n.status.clone(), n.optional));

    // Every file is known to Modrinth by its checksum.
    assert!(found.iter().all(|f| f.identified.is_some()), "all identified by checksum");
    assert_eq!(get("Aether").identified.as_ref().unwrap().title, "The Aether");

    // The Aether: a jar mod in a wrapper folder that brings ModLoaderMP,
    // PlayerAPI and ShockAhPI, and needs the AudioMod for its music.
    let aether = get("Aether");
    assert!(aether.jar_mod);
    assert!(aether.wrapper.as_deref().is_some_and(|w| w.ends_with("Jar/")));
    for lib in ["modloadermp", "playerapi", "shockahpi"] {
        assert_eq!(status("Aether", lib), Some((Status::Bundled, false)), "{lib}");
    }
    assert_eq!(status("Aether", "audiomod"), Some((Status::Missing, false)));

    // Equivalent Exchange (zip inside a zip): ModLoaderMP and old Forge.
    assert!(!get("ee-v6").nested.is_empty());
    assert_eq!(status("ee-v6", "modloadermp"), Some((Status::Missing, false)));
    assert_eq!(status("ee-v6", "forge"), Some((Status::Missing, false)));

    // Multiplayer mods need ModLoaderMP; Block Helper can use NEI.
    assert_eq!(status("ComputerCraft", "modloadermp"), Some((Status::Missing, false)));
    assert_eq!(status("SpawnEggs", "modloadermp"), Some((Status::Missing, false)));
    assert_eq!(status("BlockHelper", "nei"), Some((Status::Missing, true)));

    // Agenta also runs on newer loaders: nothing is a hard need.
    assert!(get("agenta").needs.iter().all(|n| n.optional));
    // Plain ModLoader mods need nothing else; SprintMod edits the game jar.
    assert!(get("MouseTweaks").needs.is_empty());
    assert!(get("SprintMod").jar_mod);
}
