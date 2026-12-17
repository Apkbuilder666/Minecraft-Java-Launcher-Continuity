//! Game modes on real Minecraft: worlds made for new instances (OneBlock,
//! Skyblock, Void) on the oldest and newest versions the data pack supports,
//! then opened again by a real server to check they play: the OneBlock block
//! grows back, the Skyblock island and chest are there. Also a Paper server
//! made with the OneBlock mode. Network + Java; ignored by default:
//! `MCLAUNCH_IT_JAVA25=/path/to/java25 cargo test -p mclaunch-server --test gamemodes_it -- --ignored --nocapture --test-threads=1`
//! (Minecraft 26.x needs Java 25; without it those versions are skipped.)

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mclaunch_core::progress::noop_progress;
use mclaunch_core::LauncherPaths;
use mclaunch_download::{Http, Installer};
use mclaunch_java::{JavaManager, JavaPick};
use mclaunch_loaders::Loaders;
use mclaunch_safety::SafePath;
use mclaunch_server::presets::{self, GameMode};
use mclaunch_server::worldgen::{self, WorldRequest};
use mclaunch_server::{LaunchSpec, ServerConfig, ServerKind};
use tokio::sync::{mpsc, Notify};

struct Env {
    _d: tempfile::TempDir,
    paths: LauncherPaths,
    safe: SafePath,
    l: Loaders,
    installer: Installer,
}

fn env() -> Env {
    let d = tempfile::tempdir().unwrap();
    let safe = SafePath::new(d.path()).unwrap();
    let paths = LauncherPaths::new(safe.root());
    paths.ensure_layout().unwrap();
    let installer = Installer::new(paths.clone(), safe.clone(), Http::new(false).unwrap(), 16);
    let l = Loaders::new(installer.clone());
    Env { _d: d, paths, safe, l, installer }
}

/// Java for `mc` (the system's, or `MCLAUNCH_IT_JAVA25` for versions that
/// need 25), and the version's release time; `None` when no Java fits.
async fn java_for(e: &Env, mc: &str) -> Option<(PathBuf, String)> {
    let resolved = e.installer.ensure_json_chain(mc, None).await.unwrap();
    let required = mclaunch_core::javareq::required_java(&resolved.merged);
    let release = resolved.merged.release_time.clone().unwrap_or_default();
    if required >= 25 {
        return std::env::var_os("MCLAUNCH_IT_JAVA25").map(|j| (PathBuf::from(j), release));
    }
    let runtimes = JavaManager::new(e.paths.clone(), e.safe.clone()).scan(true, false, &noop_progress()).runtimes;
    match mclaunch_java::pick_runtime(&runtimes, required, mc) {
        JavaPick::Exact(r) | JavaPick::Compatible(r) => Some((r.java_bin.clone(), release)),
        JavaPick::Missing(_) => None,
    }
}

/// Run the server in `dir` (already installed, EULA and properties set),
/// send `commands` once it is up, return everything it printed.
async fn run_commands(dir: &Path, jar: &str, java: &Path, commands: &[&str]) -> Vec<String> {
    let out = Arc::new(Mutex::new(Vec::<String>::new()));
    let o = out.clone();
    let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l| o.lock().unwrap().push(l));
    let cfg = ServerConfig { name: "check".into(), ram_mb: 1536, launch: Some(LaunchSpec::Jar(jar.into())), ..Default::default() };
    let (tx, rx) = mpsc::unbounded_channel();
    let stop = Arc::new(Notify::new());
    let task = tokio::spawn(mclaunch_server::run(cfg, dir.to_path_buf(), java.to_path_buf(), on_line, rx, stop.clone()));
    for _ in 0..600 {
        if out.lock().unwrap().iter().any(|l| l.contains("Done (")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    // a moment for the data pack's tick function
    tokio::time::sleep(Duration::from_secs(3)).await;
    for c in commands {
        tx.send(c.to_string()).unwrap();
        tokio::time::sleep(Duration::from_millis(1500)).await;
    }
    stop.notify_one();
    task.await.unwrap().unwrap();
    let lines = out.lock().unwrap().clone();
    lines
}

/// The command results (lines with "Test passed"/"Test failed"), in order.
fn results(lines: &[String]) -> Vec<bool> {
    lines
        .iter()
        .filter_map(|l| {
            if l.contains("Test passed") {
                Some(true)
            } else if l.contains("Test failed") {
                Some(false)
            } else {
                None
            }
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network + Java"]
async fn worlds_for_new_instances_play_on_real_minecraft() {
    let e = env();
    for mc in ["1.20.1", "1.21.11", "26.4.1"] {
        let Some((java, release)) = java_for(&e, mc).await else {
            println!("== {mc}: no Java for it here, skipped");
            continue;
        };
        for mode in [GameMode::OneBlock, GameMode::Skyblock, GameMode::Void] {
            let saves = e.paths.instance_dir(&format!("Inst {mc}")).join("saves");
            let name = format!("{} world", mode.label());
            let dest = saves.join(&name);
            let req = WorldRequest {
                mc: mc.into(),
                release_time: release.clone(),
                mode,
                name: name.clone(),
                seed: String::new(),
                extra: Vec::new(),
            };
            let errors = Arc::new(Mutex::new(Vec::<String>::new()));
            let errs = errors.clone();
            let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l: String| {
                if l.contains("ERROR") || l.contains("Failed to load function") {
                    errs.lock().unwrap().push(l);
                }
            });
            worldgen::generate(&e.l, &java, &req, &dest, on_line, &noop_progress()).await.unwrap();
            let errors = errors.lock().unwrap().clone();
            assert!(errors.is_empty(), "{mc} {mode:?}: errors in the server log: {errors:#?}");
            assert!(dest.join("level.dat").is_file());
            assert!(dest.join(format!("datapacks/mclaunch-{}/pack.mcmeta", mode.label().to_lowercase())).is_file());
            assert!(!dest.join("session.lock").exists());

            // Open the made world with a real server and check it.
            let check = e.paths.cache_dir().join(format!("check-{mc}-{mode:?}"));
            worldgen::copy_world(&e.safe, &dest, &check.join("world")).unwrap();
            // the vanilla server of this version (cached by the launcher)
            let cfg = ServerConfig { name: format!("check-{mc}"), kind: ServerKind::Vanilla, mc_version: mc.into(), ..Default::default() };
            mclaunch_server::install(&e.l, &cfg, Some(&java), &noop_progress()).await.unwrap();
            std::fs::copy(cfg.dir(&e.paths).join("server.jar"), check.join("server.jar")).unwrap();
            std::fs::write(check.join("eula.txt"), "eula=true\n").unwrap();
            std::fs::write(
                check.join("server.properties"),
                format!("server-port={}\nonline-mode=false\nlevel-name=world\n", free_port()),
            )
            .unwrap();
            let commands: Vec<&str> = match mode {
                GameMode::OneBlock => vec![
                    "execute if block 0 64 0 minecraft:air",
                    "setblock 0 64 0 minecraft:air",
                    "execute if block 0 64 0 minecraft:air",
                    "execute if block 0 63 0 minecraft:barrier",
                ],
                GameMode::Skyblock => vec![
                    "execute if block 1 64 5 minecraft:chest",
                    "execute if block 1 63 1 minecraft:grass_block",
                    "execute if block 1 60 1 minecraft:bedrock",
                ],
                _ => vec!["execute if block 0 63 0 minecraft:stone", "execute if block 0 62 0 minecraft:air"],
            };
            let lines = run_commands(&check, "server.jar", &java, &commands).await;
            let r = results(&lines);
            println!("== {mc} {}: {r:?}", mode.label());
            let want = match mode {
                // there, broken, grown back (not air), barrier under it
                GameMode::OneBlock => vec![false, false, true],
                GameMode::Skyblock => vec![true, true, true],
                _ => vec![true, true],
            };
            let got: Vec<bool> = r.iter().copied().take(want.len()).collect();
            assert_eq!(got, want, "{mc} {mode:?}: {:#?}", &lines[lines.len().saturating_sub(25)..]);
            e.safe.remove_dir_all(&check).ok();
        }
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "network + Java"]
async fn paper_oneblock_server() {
    let e = env();
    let mc = "1.21.1";
    let (java, release) = java_for(&e, mc).await.expect("Java 21");
    let mut cfg = ServerConfig { name: "OneBlock SMP".into(), kind: ServerKind::Paper, mc_version: mc.into(), ram_mb: 1536, ..Default::default() };
    cfg.launch = Some(mclaunch_server::install(&e.l, &cfg, Some(&java), &noop_progress()).await.unwrap());
    cfg.save(&e.paths, &e.safe).unwrap();
    let dir = cfg.dir(&e.paths);
    let mut props = mclaunch_server::read_properties(&dir);
    presets::apply(&mut props, GameMode::OneBlock, &release);
    props.set("server-port", "25688");
    mclaunch_server::write_properties(&e.safe, &dir, &props).unwrap();
    presets::write_datapack(&e.safe, &dir.join("world"), GameMode::OneBlock, &release).unwrap();
    mclaunch_server::set_eula(&e.safe, &dir, true).unwrap();
    let Some(LaunchSpec::Jar(jar)) = cfg.launch.clone() else { panic!() };
    let lines = run_commands(
        &dir,
        &jar,
        &java,
        &["execute if block 0 64 0 minecraft:air", "setblock 0 64 0 minecraft:air", "execute if block 0 64 0 minecraft:air"],
    )
    .await;
    let r = results(&lines);
    println!("== Paper {mc} OneBlock: {r:?}");
    assert_eq!(r, vec![false, false], "{:#?}", &lines[lines.len().saturating_sub(30)..]);
    assert!(!lines.iter().any(|l| l.contains("Failed to load function")));
}
