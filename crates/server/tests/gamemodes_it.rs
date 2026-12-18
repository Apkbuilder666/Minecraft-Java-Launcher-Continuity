//! Game modes on real Minecraft: Void worlds made for new instances on the
//! oldest and newest versions the data pack supports, opened again by a real
//! server to check the platform is there; and community modes (plugins, data
//! packs, mods from Modrinth) on real servers. Network + Java; ignored:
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
use mclaunch_server::presets::GameMode;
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
        let _ = tx.send(c.to_string());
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
        for mode in [GameMode::Void] {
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
                software: None,
                staged: None,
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
            let commands: Vec<&str> = vec!["execute if block 0 63 0 minecraft:stone", "execute if block 0 62 0 minecraft:air"];
            let lines = run_commands(&check, "server.jar", &java, &commands).await;
            let r = results(&lines);
            println!("== {mc} {}: {r:?}", mode.label());
            let want = vec![true, true];
            let got: Vec<bool> = r.iter().copied().take(want.len()).collect();
            assert_eq!(got, want, "{mc} {mode:?}: {:#?}", &lines[lines.len().saturating_sub(25)..]);
            e.safe.remove_dir_all(&check).ok();
        }
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port()
}

// ------------------------------------------------- community game modes

use mclaunch_loaders::community::{self, Special, Target};

/// Stage the top (or named) community pick and make a server of `kind` with
/// it, the way the New server window does. Returns the server folder, its
/// jar and Java.
async fn community_server(
    e: &Env,
    kind: ServerKind,
    mc: &str,
    mode: Special,
    by_name: Option<&str>,
    slug: Option<&str>,
) -> (ServerConfig, PathBuf, community::Staged) {
    let (java, _) = java_for(e, mc).await.expect("Java");
    let target = Target::for_server(kind.label()).unwrap();
    let found = community::find(&e.l, None, mode, &target, mc, by_name).await.unwrap();
    for c in &found.candidates {
        println!("   {:>2} {} ({} downloads) {}", c.score(), c.title, c.downloads, c.why());
    }
    let cand = match slug {
        Some(s) => found.candidates.iter().find(|c| c.slug == s).unwrap_or_else(|| panic!("{s} not found")).clone(),
        None => found.candidates.first().expect("a top pick").clone(),
    };
    println!("== {} on {} {mc}: {}", mode.label(), kind.label(), cand.title);
    let staging = e.paths.cache_dir().join("staging-it");
    let staged = community::stage(&e.l, None, mode, &cand, &target, mc, &staging, &noop_progress()).await.unwrap();
    let mut cfg = ServerConfig { name: format!("{} {}", mode.label(), kind.label()), kind, mc_version: mc.into(), ram_mb: 2048, ..Default::default() };
    if kind.needs_loader_version() {
        let software = kind.software().unwrap();
        let (v, _) = e.l.versions(software, mc).await.unwrap();
        cfg.loader_version = v.iter().find(|x| x.recommended).or_else(|| v.iter().find(|x| x.stable)).or(v.first()).map(|x| x.version.clone());
    }
    cfg.save(&e.paths, &e.safe).unwrap();
    let dir = cfg.dir(&e.paths);
    let mut props = mclaunch_server::ServerProperties::with_defaults();
    props.set("server-port", &free_port().to_string());
    mclaunch_server::write_properties(&e.safe, &dir, &props).unwrap();
    community::apply(&e.safe, &dir, "world", &staged).unwrap();
    mclaunch_server::set_eula(&e.safe, &dir, true).unwrap();
    cfg.launch = Some(mclaunch_server::install(&e.l, &cfg, Some(&java), &noop_progress()).await.unwrap());
    cfg.save(&e.paths, &e.safe).unwrap();
    (cfg, java, staged)
}

/// Paper 1.21.4 with AOneBlock (and BentoBox, pulled in as its
/// dependency): a test player joins, runs /ob, and gets an island.
/// AOneBlock on Modrinth declares 1.21.3+ and 1.20.4, not 1.21.1, so the
/// exact-version rule needs 1.21.4 here. Needs `MCLAUNCH_IT_BOT` = a folder
/// with mineflayer installed and `bot.js`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network + Java + node"]
async fn paper_bentobox_aoneblock_island() {
    let Some(bot) = std::env::var_os("MCLAUNCH_IT_BOT").map(PathBuf::from) else {
        println!("MCLAUNCH_IT_BOT not set: skipped");
        return;
    };
    let e = env();
    let (cfg, java, staged) = community_server(&e, ServerKind::Paper, "1.21.4", Special::OneBlock, None, Some("aoneblock")).await;
    let dir = cfg.dir(&e.paths);
    assert!(staged.files.iter().any(|f| f.title == "BentoBox" && f.dependency), "BentoBox came as a dependency");
    let addon = std::fs::read_dir(dir.join("plugins/BentoBox/addons")).unwrap().flatten().find(|f| f.file_name().to_string_lossy().starts_with("AOneBlock"));
    assert!(addon.is_some(), "AOneBlock in BentoBox's addons folder");
    assert!(dir.join(community::RECORD_FILE).is_file(), "recorded");
    let port = mclaunch_server::read_properties(&dir).port();
    let Some(LaunchSpec::Jar(jar)) = cfg.launch.clone() else { panic!() };

    // run the server; once it's up, the test player joins and runs /ob
    let out = Arc::new(Mutex::new(Vec::<String>::new()));
    let o = out.clone();
    let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l| o.lock().unwrap().push(l));
    let run_cfg = ServerConfig { launch: Some(LaunchSpec::Jar(jar)), ..cfg.clone() };
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let stop = Arc::new(Notify::new());
    let task = tokio::spawn(mclaunch_server::run(run_cfg, dir.clone(), java, on_line, rx, stop.clone()));
    for _ in 0..600 {
        if out.lock().unwrap().iter().any(|l| l.contains("Done (")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let bot_out = tokio::process::Command::new("node")
        .arg(bot.join("bot.js"))
        .args(["127.0.0.1", &port.to_string(), "Islander", "/ob"])
        .current_dir(&bot)
        .output()
        .await
        .unwrap();
    let bot_log = String::from_utf8_lossy(&bot_out.stdout).to_string();
    println!("{bot_log}");
    tx.send("save-all".into()).unwrap();
    tokio::time::sleep(Duration::from_secs(3)).await;
    stop.notify_one();
    task.await.unwrap().unwrap();
    let lines = out.lock().unwrap().clone();
    let plugin_lines: Vec<&String> = lines.iter().filter(|l| l.contains("BentoBox") || l.contains("AOneBlock") || l.contains("Islander")).collect();
    println!("{}", plugin_lines.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"));
    assert!(bot_log.contains("SPAWNED"), "the player joined");
    // BentoBox keeps islands in its database: one now belongs to the player
    let islands = dir.join("plugins/BentoBox/database/Island");
    let made: Vec<String> = std::fs::read_dir(&islands)
        .map(|rd| rd.flatten().filter_map(|f| std::fs::read_to_string(f.path()).ok()).filter(|t| t.contains("\"owner\"") && !t.contains("\"owner\": null")).collect())
        .unwrap_or_default();
    assert!(!made.is_empty(), "an island in {}: {:#?}", islands.display(), &lines[lines.len().saturating_sub(40)..]);
}

/// A vanilla 1.21.1 world made with the top-ranked Modrinth OneBlock data
/// pack: the world is made with the pack turned on.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network + Java"]
async fn vanilla_world_with_top_oneblock_datapack() {
    let e = env();
    let mc = "1.21.1";
    let (java, release) = java_for(&e, mc).await.expect("Java 21");
    let target = Target::DataPack;
    let found = community::find(&e.l, None, Special::OneBlock, &target, mc, None).await.unwrap();
    let top = found.candidates.first().expect("a OneBlock data pack").clone();
    println!("== top OneBlock data pack for {mc}: {} ({})", top.title, top.why());
    let staged = community::stage(&e.l, None, Special::OneBlock, &top, &target, mc, &e.paths.cache_dir().join("st"), &noop_progress())
        .await
        .unwrap();
    let dest = e.paths.instance_dir("OneBlock 1.21.1").join("saves/OneBlock");
    let req = WorldRequest {
        mc: mc.into(),
        release_time: release,
        mode: GameMode::Survival,
        name: "OneBlock".into(),
        seed: String::new(),
        extra: Vec::new(),
        software: None,
        staged: Some(staged.clone()),
    };
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    let l2 = log.clone();
    let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l| l2.lock().unwrap().push(l));
    // generate() fails if Minecraft doesn't turn the pack on
    worldgen::generate(&e.l, &java, &req, &dest, on_line, &noop_progress()).await.unwrap();
    let enabled = log.lock().unwrap().iter().find(|l| l.contains("data pack(s) enabled")).cloned().unwrap_or_default();
    println!("{enabled}");
    let file = staged.files.iter().find(|f| matches!(f.dest, community::Dest::World(_))).unwrap();
    let name = match &file.dest {
        community::Dest::World(rel) => rel.rsplit('/').next().unwrap().to_string(),
        _ => unreachable!(),
    };
    assert!(enabled.contains(&format!("file/{name}")), "{enabled}");
    assert!(dest.join("level.dat").is_file());
    assert!(dest.join("datapacks").join(&name).is_file());
}

/// A Fabric 1.21.1 server with the top-ranked Skyblock mod (and its
/// dependencies): it starts with the mod loaded.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "network + Java"]
async fn fabric_server_with_top_skyblock_mod() {
    let e = env();
    let (cfg, java, staged) = community_server(&e, ServerKind::Fabric, "1.21.1", Special::Skyblock, None, None).await;
    let dir = cfg.dir(&e.paths);
    for f in &staged.files {
        println!("   {:?} {} {}", f.dest, f.title, f.version);
    }
    assert!(!staged.mod_records.is_empty(), "recorded for Check for updates");
    assert!(dir.join("mclaunch-mods.json").is_file());
    let Some(LaunchSpec::Jar(jar)) = cfg.launch.clone() else { panic!("{:?}", cfg.launch) };
    let lines = run_commands(&dir, &jar, &java, &["list"]).await;
    let loaded: Vec<&String> = lines.iter().filter(|l| l.contains("Loading") && l.contains("mods")).collect();
    println!("{:#?}", loaded);
    assert!(lines.iter().any(|l| l.contains("Done (")), "{:#?}", &lines[lines.len().saturating_sub(30)..]);
    assert!(!lines.iter().any(|l| l.contains("Incompatible mods found") || l.contains("crash report")), "no mod errors");

    // a new Fabric instance's world, made by a Fabric server with the mods
    let release = e.installer.ensure_json_chain("1.21.1", None).await.unwrap().merged.release_time.unwrap_or_default();
    let dest = e.paths.instance_dir("Skyblock 1.21.1").join("saves/Skyblock");
    let req = WorldRequest {
        mc: "1.21.1".into(),
        release_time: release,
        mode: GameMode::Survival,
        name: "Skyblock".into(),
        seed: String::new(),
        extra: Vec::new(),
        software: Some((ServerKind::Fabric, cfg.loader_version.clone())),
        staged: Some(staged.clone()),
    };
    let log = Arc::new(Mutex::new(Vec::<String>::new()));
    let l2 = log.clone();
    let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l| l2.lock().unwrap().push(l));
    worldgen::generate(&e.l, &java, &req, &dest, on_line, &noop_progress()).await.unwrap();
    let mods_line = log.lock().unwrap().iter().find(|l| l.contains("Loading") && l.contains("mods")).cloned().unwrap_or_default();
    println!("world made by: {mods_line}");
    assert!(mods_line.contains("Loading"), "a Fabric server made it");
    assert!(dest.join("level.dat").is_file());
}
