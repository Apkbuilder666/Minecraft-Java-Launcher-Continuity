//! Jar mods on real files: real Minecraft from Mojang, real ModLoader-era
//! jar mods from Modrinth, merged into an instance's game jar that must
//! pass Verify. ModLoader itself isn't on Modrinth: a stand-in zip is used
//! unless `MCLAUNCH_IT_MODLOADER_DIR` holds real ones ("ModLoader 1.0.0.zip",
//! "ModLoader 1.2.5.zip"). The game is not started. Network; ignored by
//! default: `cargo test -p mclaunch-loaders --test jarmods_it -- --ignored --nocapture`

use std::path::{Path, PathBuf};

use mclaunch_core::progress::noop_progress;
use mclaunch_core::LauncherPaths;
use mclaunch_download::{Http, Installer};
use mclaunch_loaders::{jarmods, modloader, Loaders, Software};
use mclaunch_safety::SafePath;

async fn modrinth_file(l: &Loaders, project: &str, name_part: &str, to: &Path) -> PathBuf {
    let client = l.http().client();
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
        .find(|f| f["filename"].as_str().is_some_and(|n| n.contains(name_part)))
        .unwrap_or_else(|| panic!("{project}: no file with {name_part}"));
    let bytes = client.get(file["url"].as_str().unwrap()).send().await.unwrap().bytes().await.unwrap();
    std::fs::create_dir_all(to).unwrap();
    let path = to.join(file["filename"].as_str().unwrap());
    std::fs::write(&path, &bytes).unwrap();
    path
}

/// A ModLoader zip for `mc`: the real one if given, else a stand-in.
fn modloader_zip(dir: &Path, mc: &str) -> PathBuf {
    if let Some(real) = std::env::var_os("MCLAUNCH_IT_MODLOADER_DIR") {
        let p = Path::new(&real).join(format!("ModLoader {mc}.zip"));
        if p.is_file() {
            return p;
        }
    }
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(format!("ModLoader {mc}.zip"));
    let mut z = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
    z.start_file("ModLoader.class", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut z, format!("\u{ca}..ModLoader {mc}..").as_bytes()).unwrap();
    z.finish().unwrap();
    p
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network"]
async fn real_jar_mods_merge_and_pass_verify() {
    let d = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(d.path()).unwrap();
    let paths = LauncherPaths::new(root.clone());
    paths.ensure_layout().unwrap();
    let safe = SafePath::new(&root).unwrap();
    let l = Loaders::new(Installer::new(paths.clone(), safe.clone(), Http::new(false).unwrap(), 8));
    let downloads = root.join("downloads");

    // (Minecraft, instance, jar mods from Modrinth: project, file name part)
    type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);
    let cases: [Case; 2] = [
        ("1.0.0", "Aether Pack", &[("aether", "Aether 1.0.0")]),
        ("1.2.5", "MP Pack", &[("modloadermp", "ModLoaderMP 1.2.5 v1.zip")]),
    ];
    for (mc, instance, mods) in cases {
        let info = modloader::import(&paths, &safe, &modloader_zip(&downloads, mc)).unwrap();
        let installed = l.install_client(Software::ModLoader, &info.mc, &info.mc, None, &noop_progress()).await.unwrap();
        println!("== Minecraft {} → {}", info.mc, installed.version_id);
        let inst = paths.instance_dir(instance);
        std::fs::create_dir_all(&inst).unwrap();
        let mut files = Vec::new();
        for (project, part) in mods {
            files.push(modrinth_file(&l, project, part, &downloads).await);
        }
        for (name, res) in jarmods::import(&safe, &inst, &files) {
            println!("added {name}: {res:?}");
            res.unwrap();
        }
        let report = jarmods::check(&inst, &info.mc);
        println!("conflicts {:?}\nwarnings {:?}", report.conflicts, report.warnings);

        let built = jarmods::build(&paths, &safe, instance, &installed.version_id).unwrap().unwrap();
        assert!(built.rebuilt);
        println!("built {} with {:?}", built.version_id, built.merged);
        // the launcher's own install and Verify accept the merged jar
        l.installer.ensure_ready(&built.version_id, &noop_progress()).await.unwrap();
        let v = l.installer.verify(&built.version_id, &noop_progress()).await.unwrap();
        println!("verify: {}", v.summary());
        assert!(v.is_ok());
        let jar = paths.version_jar(&built.version_id);
        let names = mclaunch_loaders::zip_entry_names(&jar).unwrap();
        assert!(!names.iter().any(|n| n.starts_with("META-INF")), "signature removed");
        assert!(names.contains(&"ModLoader.class".to_string()), "ModLoader underneath");
        assert!(names.contains(&"net/minecraft/client/Minecraft.class".to_string()), "vanilla underneath");
        match instance {
            "Aether Pack" => {
                // from inside Aether_1.04_1_Final/Jar/, with what it bundles
                for c in ["mod_Aether.class", "BaseModMp.class", "PlayerAPI.class", "SAPI.class"] {
                    assert!(names.contains(&c.to_string()), "{c}");
                }
                assert!(!names.iter().any(|n| n.contains("READ ME") || n.starts_with("Aether_1.04")), "only the Jar folder");
            }
            _ => {
                assert!(names.contains(&"BaseModMp.class".to_string()));
                // its replaced game classes are the ones in the jar
                let mlmp = jarmods::dir(&inst).join("ModLoaderMP 1.2.5 v1.zip");
                for c in mclaunch_loaders::zip_entry_names(&mlmp).unwrap().iter().filter(|n| n.ends_with(".class")) {
                    assert_eq!(
                        mclaunch_loaders::read_zip_entry(&jar, c).unwrap(),
                        mclaunch_loaders::read_zip_entry(&mlmp, c).unwrap(),
                        "{c}"
                    );
                }
            }
        }
        // a second build reuses the jar; the shared ModLoader jar is unchanged
        assert!(!jarmods::build(&paths, &safe, instance, &installed.version_id).unwrap().unwrap().rebuilt);
        let shared = l.installer.verify(&installed.version_id, &noop_progress()).await.unwrap();
        assert!(shared.is_ok(), "{}", shared.summary());
    }

    // The Aether (for 1.0, with ModLoaderMP inside) added first in the 1.2.5
    // pack: both replace ModLoaderMP's classes (ModLoaderMP 1.2.5 is lower,
    // so it wins), and the Aether's readme says it is for Minecraft 1.0.
    let inst = paths.instance_dir("MP Pack");
    let aether = downloads.join("Aether 1.0.0 v1.04_1 Final.zip");
    jarmods::import(&safe, &inst, &[aether])[0].1.clone().unwrap();
    jarmods::save_order(&safe, &inst, &["Aether 1.0.0 v1.04_1 Final.zip".into(), "ModLoaderMP 1.2.5 v1.zip".into()]).unwrap();
    let report = jarmods::check(&inst, "1.2.5");
    println!("conflicts {:?}\nwarnings {:?}", report.conflicts, report.warnings);
    let c = report.conflicts.iter().find(|c| c.winner == "ModLoaderMP 1.2.5 v1.zip").expect("a conflict");
    assert_eq!(c.first, "Aether 1.0.0 v1.04_1 Final.zip");
    assert!(report.warnings.iter().any(|(f, w)| f.starts_with("Aether") && w.contains("Minecraft 1.0")), "{:?}", report.warnings);
    let built = jarmods::build(&paths, &safe, "MP Pack", "1.2.5-ModLoader").unwrap().unwrap();
    assert!(built.rebuilt, "the list changed");
    let jar = paths.version_jar(&built.version_id);
    let mlmp = jarmods::dir(&inst).join("ModLoaderMP 1.2.5 v1.zip");
    assert_eq!(
        mclaunch_loaders::read_zip_entry(&jar, "BaseModMp.class").unwrap(),
        mclaunch_loaders::read_zip_entry(&mlmp, "BaseModMp.class").unwrap(),
        "the lower one wins"
    );
    // as before a launch, offline: the new jar is accepted without network
    let offline = Installer::new(paths.clone(), safe.clone(), Http::new(true).unwrap(), 8);
    let ready = offline.ensure_ready(&built.version_id, &noop_progress()).await.unwrap();
    assert!(ready.is_ok(), "{}", ready.summary());
    assert!(l.installer.verify(&built.version_id, &noop_progress()).await.unwrap().is_ok());
}
