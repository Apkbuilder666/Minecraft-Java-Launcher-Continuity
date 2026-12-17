//! Local server lifecycle for the Servers screen.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use mclaunch_java::{JavaPick, JavaRuntime};
use mclaunch_loaders::Loaders;
use mclaunch_server::{ServerConfig, ServerProperties};
use tokio::sync::{mpsc, Notify};

use crate::app::{McApp, Screen, ToastKind};
use crate::backend::JobDone;

const MAX_SERVER_LINES: usize = 20_000;

pub struct RunningServer {
    pub stdin: mpsc::UnboundedSender<String>,
    pub stop: Arc<Notify>,
    pub started: Instant,
    /// Players online, from the join/leave/`list` lines of the log.
    pub players: std::collections::BTreeSet<String>,
    /// The next line holds the names of a pre-1.13 `list` reply.
    list_next: bool,
    /// Process id of the server (0 until it started).
    pub pid: Arc<std::sync::atomic::AtomicU32>,
    /// The server said "Done": it answers commands.
    pub ready: bool,
    /// TPS, memory and players over time (Performance tab).
    pub stats: crate::serverstats::ServerStats,
}

fn pick_java(
    runtimes: &[JavaRuntime],
    cfg: &ServerConfig,
    required: u32,
) -> Result<PathBuf, String> {
    if let Some(ov) = cfg.java_override.as_deref().filter(|s| !s.is_empty()) {
        if let Ok(major) = ov.parse::<u32>() {
            return runtimes
                .iter()
                .find(|r| r.info.major == major)
                .map(|r| r.java_bin.clone())
                .ok_or_else(|| {
                    format!("no Java {major} runtime found — drop a JDK {major} zip into java/")
                });
        }
        return Ok(PathBuf::from(ov));
    }
    match mclaunch_java::pick_runtime(runtimes, required, &cfg.mc_version) {
        JavaPick::Exact(r) | JavaPick::Compatible(r) => Ok(r.java_bin.clone()),
        JavaPick::Missing(m) => Err(m),
    }
}

impl McApp {
    pub fn refresh_servers(&mut self) {
        let paths = self.services().paths.clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let list = tokio::task::spawn_blocking(move || mclaunch_server::list_servers(&paths))
                .await
                .unwrap_or_default();
            b.apply(move |app| app.servers = list);
        });
    }

    pub fn push_server_line(&mut self, name: &str, line: String) {
        // Paper colours its console with terminal codes; show plain text.
        let line = crate::serverstats::strip_ansi(&line);
        if let Some(s) = self.running_servers.get_mut(name) {
            if line.contains("Done (") && line.contains("help") {
                s.ready = true;
            }
            // Answers to the automatic TPS poll stay out of the console.
            if !s.stats.on_line(&line) {
                return;
            }
            if std::mem::take(&mut s.list_next) {
                s.players = message_of(&line).split(',').map(|n| n.trim().to_string()).filter(|n| valid_player(n)).collect();
            } else {
                match player_event(&line) {
                    Some(PlayerEvent::Joined(p)) => {
                        s.players.insert(p);
                    }
                    Some(PlayerEvent::Left(p)) => {
                        s.players.remove(&p);
                    }
                    Some(PlayerEvent::List(names)) => s.players = names.into_iter().collect(),
                    Some(PlayerEvent::ListNextLine) => s.list_next = true,
                    None => {}
                }
            }
        }
        let log = self.server_logs.entry(name.to_string()).or_default();
        if log.len() >= MAX_SERVER_LINES {
            log.pop_front();
        }
        log.push_back(line);
    }

    /// Install (or reinstall) server software; worlds and plugins are kept.
    pub fn install_server(&mut self, mut cfg: ServerConfig, is_new: bool) {
        if !self.servers_ui.installing.insert(cfg.name.clone()) {
            return;
        }
        let runtimes = self.java.clone();
        let name = cfg.name.clone();
        self.backend
            .job(format!("Installing server {name}"), move |j| async move {
                let svc = j.services.clone();
                let loaders = Loaders::new(svc.installer());
                let res = async {
                    let resolved = svc
                        .installer()
                        .ensure_json_chain(&cfg.mc_version, None)
                        .await?;
                    let required = mclaunch_core::javareq::required_java(&resolved.merged);
                    let java = pick_java(&runtimes, &cfg, required).ok();
                    if java.is_none()
                        && matches!(
                            cfg.kind,
                            mclaunch_server::ServerKind::Spigot
                                | mclaunch_server::ServerKind::Forge
                                | mclaunch_server::ServerKind::NeoForge
                        )
                    {
                        anyhow::bail!("{}", pick_java(&runtimes, &cfg, required).unwrap_err());
                    }
                    let spec =
                        mclaunch_server::install(&loaders, &cfg, java.as_deref(), &j.progress)
                            .await?;
                    cfg.launch = Some(spec);
                    if cfg.created.is_none() {
                        cfg.created = Some(chrono::Utc::now());
                    }
                    cfg.save(&svc.paths, &svc.safe)?;
                    anyhow::Ok(cfg)
                }
                .await;
                let n2 = name.clone();
                j.backend.apply(move |app| {
                    app.servers_ui.installing.remove(&n2);
                });
                let cfg = res?;
                let verb = if is_new { "created" } else { "updated" };
                Ok(
                    JobDone::msg(format!("Server {name} {verb}")).then(move |app| {
                        app.servers_ui.selected = Some(cfg.name.clone());
                        app.refresh_servers();
                        if app.servers_ui.start_after_install.remove(&cfg.name) {
                            app.start_server(&cfg.name);
                        }
                    }),
                )
            });
    }

    pub fn start_server(&mut self, name: &str) {
        if self.running_servers.contains_key(name) {
            return;
        }
        let Some(cfg) = self.servers.iter().find(|s| s.name == name).cloned() else {
            return;
        };
        let dir = self.services().paths.server_dir(name);
        if !mclaunch_server::eula_accepted(&dir) {
            self.toast(
                ToastKind::Error,
                "Tick \"I accept the Minecraft EULA\" first",
            );
            return;
        }
        let runtimes = self.java.clone();
        let (stdin_tx, stdin_rx) = mpsc::unbounded_channel();
        let pid: Arc<std::sync::atomic::AtomicU32> = Arc::default();
        let stop = Arc::new(Notify::new());
        self.running_servers.insert(
            name.to_string(),
            RunningServer {
                stdin: stdin_tx,
                stop: stop.clone(),
                started: Instant::now(),
                players: Default::default(),
                list_next: false,
                pid: pid.clone(),
                ready: false,
                stats: crate::serverstats::ServerStats::new(cfg.kind, &cfg.mc_version),
            },
        );
        let name = name.to_string();
        let b = self.backend.clone();
        let svc = self.services().clone();
        self.backend.spawn(async move {
            let res = async {
                let resolved = svc
                    .installer()
                    .ensure_json_chain(&cfg.mc_version, None)
                    .await?;
                let required = mclaunch_core::javareq::required_java(&resolved.merged);
                let java = pick_java(&runtimes, &cfg, required).map_err(anyhow::Error::msg)?;
                let b2 = b.clone();
                let n2 = name.clone();
                let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(move |l| {
                    let n = n2.clone();
                    b2.apply(move |app| app.push_server_line(&n, l));
                });
                let code = mclaunch_server::run_with_pid(cfg, dir, java, on_line, stdin_rx, stop, pid).await?;
                anyhow::Ok(code)
            }
            .await;
            b.apply(move |app| {
                app.running_servers.remove(&name);
                match res {
                    Ok(Some(0)) | Ok(None) => {
                        app.toast(ToastKind::Info, format!("Server {name} stopped"))
                    }
                    Ok(Some(c)) => app.toast(
                        ToastKind::Error,
                        format!("Server {name} exited with code {c}"),
                    ),
                    Err(e) => {
                        app.push_server_line(&name, format!("[mclaunch] {e:#}"));
                        app.toast(ToastKind::Error, format!("Server {name}: {e:#}"));
                    }
                }
            });
        });
    }

    /// Every frame: sample players and memory every 5 s and ask for the
    /// TPS every 15 s, for each running server.
    pub fn servers_tick(&mut self) {
        use crate::serverstats::{process_memory_mb, SAMPLE_EVERY, TPS_EVERY};
        if let Some(name) = self.servers_ui.dev_start.clone() {
            if let Some(cfg) = self.servers.iter().find(|s| s.name == name).cloned() {
                if self.servers_ui.installing.is_empty() && !self.java.is_empty() {
                    if cfg.is_installed(&self.services().paths) {
                        self.servers_ui.dev_start = None;
                        self.servers_ui.selected = Some(name.clone());
                        self.start_server(&name);
                    } else {
                        self.install_server(cfg, false);
                    }
                }
            }
        }
        let now = Instant::now();
        let mut mem_reads = Vec::new();
        for (name, s) in self.running_servers.iter_mut() {
            if s.stats.last_sample.is_none_or(|t| now.duration_since(t) >= SAMPLE_EVERY) {
                s.stats.last_sample = Some(now);
                s.stats.players.push(s.players.len() as f64);
                let pid = s.pid.load(std::sync::atomic::Ordering::Relaxed);
                if pid != 0 {
                    mem_reads.push((name.clone(), pid));
                }
            }
            if let Some(cmd) = s.stats.tps_command.filter(|_| s.ready) {
                if s.stats.last_tps_poll.is_none_or(|t| now.duration_since(t) >= TPS_EVERY) {
                    s.stats.last_tps_poll = Some(now);
                    s.stats.awaiting_reply = Some(now + crate::serverstats::REPLY_WINDOW);
                    // straight to the server: no "> tps" in the console
                    let _ = s.stdin.send(cmd.to_string());
                }
            }
        }
        for (name, pid) in mem_reads {
            let b = self.backend.clone();
            self.backend.spawn(async move {
                let mb = tokio::task::spawn_blocking(move || process_memory_mb(pid)).await.ok().flatten();
                if let Some(mb) = mb {
                    b.apply(move |app| {
                        if let Some(s) = app.running_servers.get_mut(&name) {
                            s.stats.memory_mb.push(mb);
                        }
                    });
                }
            });
        }
    }

    pub fn stop_server(&mut self, name: &str) {
        if let Some(s) = self.running_servers.get(name) {
            s.stop.notify_one();
        }
    }

    pub fn send_server_command(&mut self, name: &str, command: String) {
        let Some(tx) = self.running_servers.get(name).map(|s| s.stdin.clone()) else {
            return;
        };
        self.push_server_line(name, format!("> {command}"));
        let _ = tx.send(command);
    }

    pub fn save_server_properties(&mut self, name: &str, props: &ServerProperties) {
        if self.running_servers.contains_key(name) {
            self.toast(
                ToastKind::Error,
                "Stop the server before editing server.properties (it rewrites the file on exit)",
            );
            return;
        }
        let svc = self.services().clone();
        let dir = svc.paths.server_dir(name);
        match mclaunch_server::write_properties(&svc.safe, &dir, props) {
            Ok(()) => self.toast(ToastKind::Success, "server.properties saved"),
            Err(e) => self.toast(ToastKind::Error, e.to_string()),
        }
    }

    pub fn trash_server(&mut self, name: String, typed: String) {
        if self.running_servers.contains_key(&name) {
            self.toast(ToastKind::Error, "Stop the server first");
            return;
        }
        self.backend
            .job(format!("Deleting server {name}"), move |j| async move {
                let safe = j.services.safe.clone();
                let n = name.clone();
                tokio::task::spawn_blocking(move || safe.trash_server(&n, &typed)).await??;
                Ok(
                    JobDone::msg(format!("Server {name} moved to the recycle bin")).then(
                        move |app| {
                            app.servers.retain(|s| s.name != name);
                            app.server_logs.remove(&name);
                            if app.servers_ui.selected.as_deref() == Some(name.as_str()) {
                                app.servers_ui.selected = None;
                            }
                        },
                    ),
                )
            });
    }

    /// Start the selected instance and join a local server.
    pub fn join_local_server(&mut self, port: u16) {
        let Some(name) = self.selected_instance().map(|i| i.name.clone()) else {
            self.toast(ToastKind::Error, "Select an instance to join with");
            return;
        };
        self.quick_join = format!("localhost:{port}");
        self.screen = Screen::Play;
        self.launch_instance(&name);
    }
}

// ------------------------------------------------------------- players

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    Joined(String),
    Left(String),
    /// Reply to `list` (1.13+: names on the same line).
    List(Vec<String>),
    /// Reply to `list` in old versions: names follow on the next line.
    ListNextLine,
}

/// The text after the log prefix (`[12:00:00] [Server thread/INFO]: `).
fn message_of(line: &str) -> &str {
    // 1.7+: `[time] [thread/LEVEL]: msg`; older: `date time [LEVEL] msg`.
    if let Some(i) = line.find("]: ") {
        return &line[i + 3..];
    }
    match line.find("] ") {
        Some(i) => &line[i + 2..],
        None => line.trim_start_matches(|c: char| c == '>' || c.is_whitespace()),
    }
}

/// Minecraft usernames: 1–16 letters, digits and underscores.
pub fn valid_player(n: &str) -> bool {
    (1..=16).contains(&n.len()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn player_event(line: &str) -> Option<PlayerEvent> {
    let msg = message_of(line).trim();
    if let Some(n) = msg.strip_suffix(" joined the game") {
        return valid_player(n).then(|| PlayerEvent::Joined(n.to_string()));
    }
    if let Some(n) = msg.strip_suffix(" left the game") {
        return valid_player(n).then(|| PlayerEvent::Left(n.to_string()));
    }
    let rest = msg.strip_prefix("There are ")?;
    if rest.contains("players online:") {
        let names = rest.split_once("online:").map(|(_, n)| n.trim()).unwrap_or("");
        if rest.contains(" of a max of ") || !names.is_empty() {
            return Some(PlayerEvent::List(
                names.split(',').map(|n| n.trim().to_string()).filter(|n| valid_player(n)).collect(),
            ));
        }
        return Some(PlayerEvent::ListNextLine);
    }
    None
}

/// Names in one of the server's JSON lists (`ops.json`, `whitelist.json`,
/// `banned-players.json`).
pub fn read_name_list(dir: &std::path::Path, file: &str) -> Vec<String> {
    let Ok(bytes) = std::fs::read(dir.join(file)) else { return Vec::new() };
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let mut names: Vec<String> = v
        .as_array()
        .map(|a| a.iter().filter_map(|e| e.get("name").and_then(|n| n.as_str()).map(str::to_string)).collect())
        .unwrap_or_default();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_lines() {
        let p = |l: &str| player_event(l);
        assert_eq!(p("[12:00:01] [Server thread/INFO]: Steve joined the game"), Some(PlayerEvent::Joined("Steve".into())));
        assert_eq!(p("[12:00:09] [Server thread/INFO]: Steve left the game"), Some(PlayerEvent::Left("Steve".into())));
        assert_eq!(p("[12:00:09] [Server thread/INFO]: <Steve> I joined the game"), None, "chat is not a join");
        assert_eq!(
            p("[12:01:00] [Server thread/INFO]: There are 2 of a max of 20 players online: Steve, Alex_2"),
            Some(PlayerEvent::List(vec!["Steve".into(), "Alex_2".into()]))
        );
        assert_eq!(p("[12:01:00] [Server thread/INFO]: There are 0 of a max of 20 players online: "), Some(PlayerEvent::List(vec![])));
        assert_eq!(p("2013-05-01 12:00:00 [INFO] There are 1/20 players online:"), Some(PlayerEvent::ListNextLine));
        assert_eq!(p("[12:00:00] [Server thread/INFO]: Done (3.2s)!"), None);
    }

    #[test]
    fn name_lists() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("ops.json"), r#"[{"uuid":"x","name":"zed","level":4},{"uuid":"y","name":"Amy","level":4}]"#).unwrap();
        assert_eq!(read_name_list(d.path(), "ops.json"), ["Amy", "zed"]);
        assert!(read_name_list(d.path(), "whitelist.json").is_empty());
    }
}
