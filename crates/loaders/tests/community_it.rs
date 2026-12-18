//! Community game modes against live Modrinth: what is found and ranked
//! for each target, and staging (download + checks) of the top pick.
//! Network; ignored by default:
//! `cargo test -p mclaunch-loaders --test community_it -- --ignored --nocapture`

use mclaunch_core::progress::noop_progress;
use mclaunch_core::{LauncherPaths, LoaderKind};
use mclaunch_download::{Http, Installer};
use mclaunch_loaders::community::{self, Dest, Special, Target};
use mclaunch_loaders::Loaders;
use mclaunch_safety::SafePath;

fn loaders() -> (tempfile::TempDir, Loaders) {
    let d = tempfile::tempdir().unwrap();
    let safe = SafePath::new(d.path()).unwrap();
    let paths = LauncherPaths::new(safe.root());
    paths.ensure_layout().unwrap();
    let l = Loaders::new(Installer::new(paths, safe, Http::new(false).unwrap(), 8));
    (d, l)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network"]
async fn finds_and_ranks_for_each_target() {
    let (_d, l) = loaders();
    let cases = [
        (Special::OneBlock, Target::for_server("paper").unwrap(), "1.21.4"),
        (Special::OneBlock, Target::for_server("paper").unwrap(), "1.21.1"),
        (Special::OneBlock, Target::DataPack, "1.21.1"),
        (Special::Skyblock, Target::Mod { loader: LoaderKind::Fabric }, "1.21.1"),
        (Special::Skyblock, Target::for_server("paper").unwrap(), "1.21.4"),
    ];
    for (mode, target, mc) in cases {
        let found = community::find(&l, None, mode, &target, mc, None).await.unwrap();
        println!("== {} as {} for {mc}: {} candidates {:?}", mode.label(), target.noun(), found.candidates.len(), found.notes);
        for c in &found.candidates {
            let v = c.version.as_ref().unwrap();
            println!(
                "   {:>2} {:<34} {:>9} dl {} {:<40} v{} {:?}",
                c.score(),
                c.title,
                c.downloads,
                &c.updated[..10.min(c.updated.len())],
                c.why(),
                v.file.version,
                v.loaders
            );
            assert!(v.game_versions.iter().any(|g| g == mc), "declares {mc}");
        }
        assert!(!found.candidates.is_empty(), "{} {}", mode.label(), mc);
    }
    // the picker's quick check, for every mode
    for mode in Special::ALL {
        for (t, name) in [(Target::for_server("paper").unwrap(), "paper"), (Target::DataPack, "data pack"), (Target::Mod { loader: LoaderKind::Fabric }, "fabric")] {
            let a = community::availability(&l, mode, &t, "1.21.1").await;
            println!("   {:<12} {:<9} {:?}", mode.label(), name, a);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network"]
async fn stages_bentobox_with_aoneblock() {
    let (d, l) = loaders();
    let target = Target::for_server("paper").unwrap();
    let found = community::find(&l, None, Special::OneBlock, &target, "1.21.4", Some("AOneBlock")).await.unwrap();
    let c = found.candidates.iter().find(|c| c.slug == "aoneblock").expect("AOneBlock for 1.21.4");
    let staged = community::stage(&l, None, Special::OneBlock, c, &target, "1.21.4", &d.path().join("staging"), &noop_progress()).await.unwrap();
    for f in &staged.files {
        println!("   {:?} {} {} dep={}", f.dest, f.title, f.version, f.dependency);
    }
    assert!(staged.files.iter().any(|f| matches!(&f.dest, Dest::Root(p) if p.starts_with("plugins/BentoBox/addons/AOneBlock"))));
    assert!(staged.files.iter().any(|f| f.title == "BentoBox" && f.dependency && matches!(&f.dest, Dest::Root(p) if p.starts_with("plugins/BentoBox-") || p.starts_with("plugins/bentobox"))));
}
