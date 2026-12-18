//! ModLoader auto-setup on real files: `MCLAUNCH_IT_MODS` = a folder of
//! ModLoader mods, `MCLAUNCH_IT_INSTANCE` = the instance folder to set up
//! (inside a launcher folder). Ignored by default:
//! `cargo test -p mclaunch-loaders --test mlsetup_it -- --ignored --nocapture`

use mclaunch_safety::SafePath;

#[test]
#[ignore = "needs real files"]
fn sets_up_real_modloader_mods() {
    let (Some(mods), Some(inst)) = (std::env::var_os("MCLAUNCH_IT_MODS"), std::env::var_os("MCLAUNCH_IT_INSTANCE")) else {
        return;
    };
    let inst = std::path::PathBuf::from(inst);
    let root = inst.parent().unwrap().parent().unwrap();
    let safe = SafePath::new(root).unwrap();
    let mut files: Vec<_> = std::fs::read_dir(mods).unwrap().flatten().map(|e| e.path()).collect();
    files.sort();
    let r = mclaunch_loaders::mlsetup::setup(&safe, &inst, &files);
    println!("{}", r.summary());
    for m in mclaunch_loaders::jarmods::list(&inst) {
        println!("jar mod: {}", m.name);
    }
    let check = mclaunch_loaders::jarmods::check(&inst, "1.2.5");
    for c in &check.conflicts {
        println!("conflict: {} and {} share {} classes (e.g. {}), {} wins", c.first, c.winner, c.classes, c.example, c.winner);
    }
    for (f, w) in &check.warnings {
        println!("warning: {f}: {w}");
    }
    assert!(r.errors.is_empty(), "{:?}", r.errors);
}
