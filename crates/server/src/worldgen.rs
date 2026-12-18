//! Make a world for a new instance with Minecraft's own server: the vanilla
//! server of the same version runs once in a scratch folder with the game
//! mode's settings and data pack, saves, stops, and the world is copied into
//! the instance's `saves/`. That gives a real world file for every version
//! and every mode (singleplayer worlds can't be made without starting the
//! game otherwise). It needs the Minecraft EULA accepted (the server's
//! rules); the UI asks first.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mclaunch_core::{Progress, ProgressFn};
use mclaunch_loaders::Loaders;
use mclaunch_safety::SafePath;
use tokio::sync::{mpsc, Notify};

use crate::presets::{self, GameMode};
use crate::{LaunchSpec, Result, ServerConfig, ServerError, ServerProperties};

/// What world to make.
#[derive(Debug, Clone)]
pub struct WorldRequest {
    /// Minecraft version id and its release time.
    pub mc: String,
    pub release_time: String,
    pub mode: GameMode,
    /// The world's name (its folder in `saves/` too).
    pub name: String,
    /// Empty: random.
    pub seed: String,
    /// More `server.properties` settings (advanced: difficulty, …), set
    /// after the mode's.
    pub extra: Vec<(String, String)>,
    /// The server that makes it: `None` for vanilla, else a modded one
    /// (Fabric, Forge, NeoForge) and its loader version, so mods are active
    /// while the world is made.
    pub software: Option<(crate::ServerKind, Option<String>)>,
    /// A community mode's files (mods, data packs), put in place before the
    /// world's first start.
    pub staged: Option<mclaunch_loaders::community::Staged>,
}

/// How long the server may take to make the world.
const START_TIMEOUT: Duration = Duration::from_secs(600);

/// Server output that says the world is ready / the data pack has set it up.
#[derive(Default)]
struct Seen {
    done: bool,
    setup: bool,
    /// "There are N data pack(s) enabled: …"
    packs_line: String,
    last: Vec<String>,
}

fn free_port() -> u16 {
    std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|a| a.port())
        .unwrap_or(25565)
}

/// Make the world and put it at `dest` (`instances/<name>/saves/<world>`,
/// which must not exist). `java` runs the server. `on_line` gets the
/// server's output.
pub async fn generate(
    l: &Loaders,
    java: &Path,
    req: &WorldRequest,
    dest: &Path,
    on_line: Arc<dyn Fn(String) + Send + Sync>,
    progress: &ProgressFn,
) -> Result<()> {
    if !mclaunch_safety::is_plain_name(&req.name) || req.name.trim().is_empty() {
        return Err(ServerError::Failed(format!("\"{}\" can't be a world name", req.name)));
    }
    req.mode.available(&req.release_time).map_err(ServerError::Failed)?;
    if dest.exists() {
        return Err(ServerError::Failed(format!("A world named {} already exists", req.name)));
    }
    let safe = l.safe().clone();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let work = l.cache_dir("worldgen").join(format!("{}-{:x}", std::process::id(), nanos & 0xffff_ffff));
    safe.create_dir_all(&work)?;
    let result = async {
        let launch = match &req.software {
            None => {
                progress(Progress::stage(format!("Downloading the Minecraft {} server to make the world", req.mc)));
                crate::vanilla_server_jar(l, &req.mc, &work.join("server.jar")).await?;
                LaunchSpec::Jar("server.jar".into())
            }
            Some((kind, loader_version)) => {
                progress(Progress::stage(format!("Installing a {} {} server to make the world", kind.label(), req.mc)));
                let cfg = ServerConfig {
                    name: "world".into(),
                    kind: *kind,
                    mc_version: req.mc.clone(),
                    loader_version: loader_version.clone(),
                    ..Default::default()
                };
                crate::install_in(l, &cfg, &work, Some(java), progress).await?
            }
        };
        safe.write(&work.join("eula.txt"), b"# accepted in mclaunch before making the world\neula=true\n")?;
        let mut props = ServerProperties::with_defaults();
        props.set("level-name", &req.name);
        props.set("server-port", &free_port().to_string());
        props.set("online-mode", "false");
        props.set("level-seed", req.seed.trim());
        // only the launcher talks to it
        props.set("server-ip", "127.0.0.1");
        presets::apply(&mut props, req.mode, &req.release_time);
        for (k, v) in &req.extra {
            props.set(k, v);
        }
        safe.write(&work.join("server.properties"), props.to_text().as_bytes())?;
        presets::write_datapack(&safe, &work.join(&req.name), req.mode, &req.release_time)?;
        // the community mode's mods and data packs, active from the start
        let mut packs: Vec<String> = Vec::new();
        if let Some(st) = &req.staged {
            mclaunch_loaders::community::apply(&safe, &work, &req.name, st)?;
            packs = st
                .files
                .iter()
                .filter_map(|f| match &f.dest {
                    mclaunch_loaders::community::Dest::World(rel) => rel.rsplit('/').next().map(|n| format!("file/{n}")),
                    _ => None,
                })
                .collect();
        }

        progress(Progress::stage(format!("Making the {} world", req.mode.label())));
        let seen = Arc::new(Mutex::new(Seen::default()));
        let wake = Arc::new(Notify::new());
        let forward = {
            let (seen, wake, on_line) = (seen.clone(), wake.clone(), on_line.clone());
            Arc::new(move |line: String| {
                {
                    let mut s = seen.lock().unwrap_or_else(|e| e.into_inner());
                    s.done |= line.contains("Done (");
                    s.setup |= line.contains("Test passed");
                    if line.contains("data pack(s) enabled") {
                        s.packs_line = line.clone();
                    }
                    s.last.push(line.clone());
                    if s.last.len() > 20 {
                        s.last.remove(0);
                    }
                }
                wake.notify_one();
                on_line(line);
            }) as Arc<dyn Fn(String) + Send + Sync>
        };
        let cfg = ServerConfig {
            name: format!("{} world", req.mode.label()),
            ram_mb: 2048,
            launch: Some(launch),
            ..Default::default()
        };
        let (tx, rx) = mpsc::unbounded_channel::<String>();
        let stop = Arc::new(Notify::new());
        let server = tokio::spawn(crate::run(cfg, work.clone(), java.to_path_buf(), forward, rx, stop.clone()));
        let last = |seen: &Arc<Mutex<Seen>>| seen.lock().map(|s| s.last.join("\n")).unwrap_or_default();
        let ready = tokio::time::timeout(START_TIMEOUT, async {
            loop {
                if seen.lock().map(|s| s.done).unwrap_or(false) {
                    return true;
                }
                if server.is_finished() {
                    return false;
                }
                let _ = tokio::time::timeout(Duration::from_millis(500), wake.notified()).await;
            }
        })
        .await
        .unwrap_or(false);
        if !ready {
            stop.notify_one();
            let _ = server.await;
            return Err(ServerError::Failed(format!(
                "Minecraft's server didn't finish making the world:\n{}",
                last(&seen)
            )));
        }
        // the data pack sets the world up once the spawn chunk is loaded
        if req.mode.uses_datapack() {
            progress(Progress::stage("Building the start of the world"));
            let mut ok = false;
            for _ in 0..60 {
                let _ = tx.send("execute if score #setup mclaunch matches 1".into());
                tokio::time::sleep(Duration::from_millis(1000)).await;
                if seen.lock().map(|s| s.setup).unwrap_or(false) {
                    ok = true;
                    break;
                }
            }
            if !ok {
                stop.notify_one();
                let _ = server.await;
                return Err(ServerError::Failed(format!(
                    "The {} data pack didn't set the world up:\n{}",
                    req.mode.label(),
                    last(&seen)
                )));
            }
        }
        // a community data pack must really be on
        if !packs.is_empty() {
            let _ = tx.send("datapack list enabled".into());
            for _ in 0..30 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if seen.lock().map(|s| !s.packs_line.is_empty()).unwrap_or(false) {
                    break;
                }
            }
            let enabled = seen
                .lock()
                .map(|s| s.packs_line.clone())
                .unwrap_or_default();
            if let Some(missing) = packs.iter().find(|p| !enabled.contains(p.as_str())) {
                stop.notify_one();
                let _ = server.await;
                return Err(ServerError::Failed(format!(
                    "Minecraft didn't turn on the data pack {missing}:\n{}",
                    last(&seen)
                )));
            }
        }
        progress(Progress::stage("Saving the world"));
        stop.notify_one();
        match server.await {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => return Err(e),
            Err(e) => return Err(ServerError::Failed(format!("the server task failed: {e}"))),
        }
        let made = work.join(&req.name);
        if !made.join("level.dat").is_file() {
            return Err(ServerError::Failed(format!("No world was saved:\n{}", last(&seen))));
        }
        progress(Progress::stage(format!("Copying the world into {}", dest.display())));
        copy_world(&safe, &made, dest)?;
        Ok(())
    }
    .await;
    // the scratch folder (server jar, libraries, logs) is not needed again
    if let Err(e) = safe.remove_dir_all(&work) {
        tracing::warn!(error = %e, dir = %work.display(), "could not remove the world-making folder");
    }
    result
}

/// Copy a world folder to `dest` without replacing anything (saves/ only
/// takes new files). `session.lock` is left out.
pub fn copy_world(safe: &SafePath, from: &Path, dest: &Path) -> Result<()> {
    let mut stack: Vec<PathBuf> = vec![from.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rel = dir.strip_prefix(from).unwrap_or(Path::new(""));
        safe.create_dir_all(&dest.join(rel))?;
        let entries = std::fs::read_dir(&dir).map_err(|source| ServerError::Io { path: dir.clone(), source })?;
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if e.file_name() != "session.lock" {
                safe.copy_new(&p, &dest.join(rel).join(e.file_name()))?;
            }
        }
    }
    Ok(())
}
