//! Drive the real app headlessly: build `McApp`, run frames, find widgets
//! through the accessibility tree and click them.

use std::path::Path;
use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;
use mclaunch_core::{Config, InstanceConfig, LauncherPaths};

use crate::app::{McApp, Screen};

pub struct Harness {
    _rt: tokio::runtime::Runtime,
    pub ctx: egui::Context,
    pub app: McApp,
    frame: eframe::Frame,
    nodes: Vec<(String, egui::Rect)>,
    checkboxes: Vec<egui::Rect>,
}

impl Harness {
    pub fn new(root: &Path, instances: &[&str]) -> Self {
        Self::with_network(root, instances, false)
    }

    /// `online`: the app may use the network (for opt-in live tests).
    pub fn with_network(root: &Path, instances: &[&str], online: bool) -> Self {
        let safe = mclaunch_safety::SafePath::new(root).unwrap();
        let paths = LauncherPaths::new(safe.root());
        paths.ensure_layout().unwrap();
        for name in instances {
            let mut cfg = InstanceConfig::new(name, "1.20.1", 2048);
            cfg.loader = mclaunch_core::LoaderKind::Fabric;
            cfg.save(&paths, &safe).unwrap();
        }
        let config = Config {
            accounts: vec!["Steve".into()],
            offline_mode: !online,
            check_launcher_updates: false,
            ..Default::default()
        };
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let services = crate::backend::Services {
            paths: paths.clone(),
            safe,
            http: mclaunch_download::Http::new(!online).unwrap(),
            threads: Arc::new(AtomicUsize::new(4)),
        };
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = McApp::new(&cc, services, config, rt.handle().clone(), Vec::new());
        let mut h = Self {
            _rt: rt,
            ctx,
            app,
            frame: eframe::Frame::_new_kittest(),
            nodes: Vec::new(),
            checkboxes: Vec::new(),
        };
        h.run_until(|app| app.instances.len() == instances.len());
        h
    }

    pub fn step(&mut self, events: Vec<egui::Event>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1180.0, 740.0),
            )),
            events,
            ..Default::default()
        };
        let (app, frame) = (&mut self.app, &mut self.frame);
        let out = self.ctx.run(input, |ctx| {
            eframe::App::update(app, ctx, frame);
        });
        if let Some(update) = out.platform_output.accesskit_update {
            let rect = |b: egui::accesskit::Rect| {
                egui::Rect::from_min_max(
                    egui::pos2(b.x0 as f32, b.y0 as f32),
                    egui::pos2(b.x1 as f32, b.y1 as f32),
                )
            };
            self.checkboxes = update
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == egui::accesskit::Role::CheckBox)
                .filter_map(|(_, n)| n.bounds().map(rect))
                .collect();
            self.checkboxes.sort_by(|a, b| a.top().total_cmp(&b.top()));
            self.nodes = update
                .nodes
                .iter()
                .filter_map(|(_, n)| {
                    let label = n.label().or(n.value())?.to_string();
                    let b = n.bounds()?;
                    let rect = egui::Rect::from_min_max(
                        egui::pos2(b.x0 as f32, b.y0 as f32),
                        egui::pos2(b.x1 as f32, b.y1 as f32),
                    );
                    Some((label, rect))
                })
                .collect();
        }
    }

    /// Run frames (letting background jobs finish) until `done` holds.
    pub fn run_until(&mut self, done: impl Fn(&McApp) -> bool) {
        let start = Instant::now();
        while !done(&self.app) {
            assert!(start.elapsed() < Duration::from_secs(10), "timed out");
            self.step(Vec::new());
            std::thread::sleep(Duration::from_millis(20));
        }
        self.step(Vec::new());
    }

    /// Rects of widgets whose accessible label is exactly `label`, in
    /// reading order (top to bottom, left to right).
    pub fn find(&self, label: &str) -> Vec<egui::Rect> {
        let mut v: Vec<egui::Rect> = self
            .nodes
            .iter()
            .filter(|(l, _)| l == label)
            .map(|(_, r)| *r)
            .collect();
        v.sort_by(|a, b| {
            let key = |r: &egui::Rect| ((r.top() / 24.0) as i32, r.left() as i32);
            key(a).cmp(&key(b))
        });
        v
    }

    pub fn click_at(&mut self, pos: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.step(vec![egui::Event::PointerMoved(pos)]);
        self.step(vec![press(true)]);
        self.step(vec![press(false)]);
        self.step(Vec::new());
    }

    pub fn click(&mut self, label: &str, nth: usize) {
        let rects = self.find(label);
        let r = rects
            .get(nth)
            .unwrap_or_else(|| panic!("no widget #{nth} labelled {label:?}: {:?}", self.labels()));
        self.click_at(r.center());
    }

    pub fn labels(&self) -> Vec<String> {
        self.nodes.iter().map(|(l, _)| l.clone()).collect()
    }
}

#[test]
fn instance_card_buttons() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Alpha", "Beta"]);
    h.app.screen = Screen::Instances;
    h.step(Vec::new());
    h.step(Vec::new());
    eprintln!("labels: {:?}", h.labels());

    h.click("✏", 0);
    assert!(h.app.instance_dialog.is_some(), "Edit opens the dialog");
    h.app.instance_dialog = None;
    h.step(Vec::new());

    // Delete lives in the card's ☰ menu.
    h.click("☰", 1);
    h.click("🗑 Delete…", 0);
    assert_eq!(
        h.app.delete_dialog.as_ref().map(|d| d.name.as_str()),
        Some("Beta"),
        "Delete asks about the right instance"
    );
    h.app.delete_dialog = None;
    h.step(Vec::new());

    h.click("☰", 0);
    h.click("⬆ Export / share…", 0);
    assert_eq!(h.app.export_dialog.as_ref().map(|d| d.instance.as_str()), Some("Alpha"));
    h.app.export_dialog = None;
    h.step(Vec::new());

    h.click("🌍", 1);
    assert_eq!(h.app.screen, Screen::Worlds, "the globe opens the instance's worlds");
    assert_eq!(h.app.worlds_ui.instance.as_deref(), Some("Beta"));
    h.app.screen = Screen::Instances;
    h.step(Vec::new());
    h.step(Vec::new());

    h.click("☰", 0);
    h.click("📋 Duplicate", 0);
    h.run_until(|app| app.instances.len() == 3);
}

fn fabric_jar(path: &Path, id: &str, name: &str) {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    z.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    write!(
        z,
        r#"{{"id": "{id}", "name": "{name}", "version": "1.0", "depends": {{"minecraft": "1.20.1"}}}}"#
    )
    .unwrap();
    z.finish().unwrap();
}

#[test]
fn mods_screen_import_toggle_remove_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Alpha"]);
    h.click("🔌  Mods", 0);
    assert_eq!(h.app.screen, Screen::Mods);
    h.run_until(|app| app.mods_ui.loaded_for.is_some());
    assert_eq!(
        h.app.mods_ui.target,
        Some(crate::views::mods::ModsTarget::Instance("Alpha".into()))
    );

    let jar = dir.path().join("zoom.jar");
    fabric_jar(&jar, "zoom", "Zoomy");
    h.app.import_mod_jars(vec![jar]);
    h.run_until(|app| app.mods_ui.installed.len() == 1 && !app.mods_ui.loading);
    assert_eq!(h.app.mods_ui.installed[0].name, "Zoomy", "listed by its mod name");

    // Untick: disabled, not deleted.
    let cb = h.checkboxes[h.checkboxes.len() - 1];
    h.click_at(cb.center());
    let mods = dir.path().join("instances/Alpha/mods");
    h.run_until(|app| app.mods_ui.installed.first().is_some_and(|m| !m.enabled));
    assert!(mods.join("zoom.jar.disabled").is_file());
    let cb = h.checkboxes[h.checkboxes.len() - 1];
    h.click_at(cb.center());
    h.run_until(|app| app.mods_ui.installed.first().is_some_and(|m| m.enabled));
    assert!(mods.join("zoom.jar").is_file());

    // Remove asks first; Cancel keeps the file.
    h.click("🗑", 0);
    assert!(h.app.mods_ui.confirm_remove.is_some());
    h.step(Vec::new());
    h.click("Cancel", 0);
    assert!(h.app.mods_ui.confirm_remove.is_none());
    assert!(mods.join("zoom.jar").is_file());

    // Browse tab and the global target.
    // "Find mods" opens Browse → Mods (searching moved there).
    h.click("🔎 Find mods (Browse)", 0);
    assert_eq!(h.app.screen, Screen::Browse);
    assert!(h.app.content_ui.mods);
    h.step(Vec::new());
    assert_eq!(h.app.mods_ui.tab, crate::views::mods::Tab::Browse);
    h.app.screen = Screen::Mods;
    h.step(Vec::new());
    assert!(h.find("Use global mods").is_empty(), "global mods are gone");
}

#[test]
fn version_family_and_logs_follow() {
    use mclaunch_download::install::InstalledVersion;
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Alpha"]);
    let v = |id: &str, parent: Option<&str>| InstalledVersion {
        id: id.into(),
        inherits_from: parent.map(Into::into),
        kind: None,
        has_integrity: true,
    };
    h.app.installed = vec![
        v("1.20.1", None),
        v("1.20.1-forge-47.2.0", Some("1.20.1")),
        v("fabric-loader-0.16.5-1.20.1", Some("1.20.1")),
        v("1.20.1-OptiFine_HD_U_I6", Some("1.20.1")),
        v("1.21", None),
        v("fabric-loader-0.16.5-1.21", Some("1.21")),
    ];
    // vanilla: itself first, then every loader version built on it
    let fam = h.app.version_family("1.20.1");
    assert_eq!(fam[0], "1.20.1");
    assert_eq!(fam.len(), 4);
    assert!(!fam.iter().any(|f| f.contains("1.21")));
    // a loader version: its base first, then itself (not its siblings)
    assert_eq!(h.app.version_family("1.20.1-forge-47.2.0"), ["1.20.1", "1.20.1-forge-47.2.0"]);
    assert_eq!(h.app.version_family("1.21"), ["1.21", "fabric-loader-0.16.5-1.21"]);

    // Logs: a short log (fewer lines than fit) is drawn with Follow on.
    h.app.screen = Screen::Logs;
    for i in 0..5 {
        h.app.push_log(mclaunch_launch::LogLine::launcher(format!("start {i}")));
    }
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l.contains("start 4")), "a short log is visible");
    assert!(h.labels().iter().any(|l| l.contains("start 0")), "a short log starts at the top");

    // A long log with Follow on renders without panicking and
    // scrolling up turns Follow off.
    for i in 0..2000 {
        h.app.push_log(mclaunch_launch::LogLine::launcher(format!("line {i}")));
    }
    h.app.screen = Screen::Logs;
    assert!(h.app.log_ui.follow);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.app.log_ui.follow);
    let shown = |h: &Harness, text: &str| h.labels().iter().any(|l| l.contains(text));
    assert!(shown(&h, "line 1999"), "the newest line is drawn (not a blank log): {:?}", h.labels().iter().filter(|l| l.contains("line")).count());
    // New lines keep Follow on and stay in view.
    for i in 2000..2050 {
        h.app.push_log(mclaunch_launch::LogLine::launcher(format!("line {i}")));
        h.step(Vec::new());
    }
    h.step(Vec::new());
    assert!(h.app.log_ui.follow, "new lines don't switch Follow off");
    assert!(shown(&h, "line 2049"), "Follow keeps the newest line in view");
    let center = egui::pos2(600.0, 400.0);
    h.step(vec![egui::Event::PointerMoved(center)]);
    h.step(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 300.0),
        modifiers: egui::Modifiers::NONE,
    }]);
    h.step(Vec::new());
    assert!(!h.app.log_ui.follow, "scrolling up stops following");
    assert!(h.labels().iter().filter(|l| l.contains("line ")).count() > 0, "text still drawn after scrolling");
    // Ticking Follow again jumps back to the end.
    h.app.log_ui.follow = true;
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.app.log_ui.follow);
    assert!(shown(&h, "line 2049"));
}

#[test]
fn mods_screen_updates_by_itself() {
    use mclaunch_loaders::modcheck::IssueKind;
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Alpha"]);
    h.click("🔌  Mods", 0);
    h.run_until(|app| app.mods_ui.loaded_for.is_some() && !app.mods_ui.loading);
    assert!(h.app.mods_ui.installed.is_empty());
    let mods = dir.path().join("instances/Alpha/mods");
    std::fs::create_dir_all(&mods).unwrap();

    // A jar copied in from outside the launcher shows up, and so does the
    // problem it brings (a Forge mod on Fabric), with no reload clicked.
    let mut z = zip::ZipWriter::new(std::fs::File::create(mods.join("forge-only.jar")).unwrap());
    z.start_file("META-INF/mods.toml", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut z, b"[[mods]]\nmodId=\"forgeonly\"\ndisplayName=\"Forge Only\"\nversion=\"1\"\n").unwrap();
    z.finish().unwrap();
    h.run_until(|app| app.mods_ui.installed.len() == 1);
    h.run_until(|app| app.mods_ui.issues.iter().any(|i| i.kind == IssueKind::WrongLoader));
    assert!(h.app.mods_ui.issues_open, "new problems open the list");

    // Deleted outside the launcher: the list and the problem go away.
    std::fs::remove_file(mods.join("forge-only.jar")).unwrap();
    h.run_until(|app| app.mods_ui.installed.is_empty() && app.mods_ui.issues.is_empty());
}

#[test]
fn game_options_rebind_and_pack_order() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Alpha"]);
    let idir = dir.path().join("instances/Alpha");
    std::fs::create_dir_all(idir.join("resourcepacks")).unwrap();
    std::fs::write(idir.join("resourcepacks/Extra.zip"), b"x").unwrap();
    std::fs::write(
        idir.join("options.txt"),
        "version:3955\nfov:0.0\nresourcePacks:[\"vanilla\",\"file/mclaunch-skin-a.zip\"]\nkey_key.forward:key.keyboard.w\nkey_key.jump:key.keyboard.space\n",
    )
    .unwrap();
    h.app.open_game_options("Alpha", crate::views::gameoptions::Tab::Controls);
    h.step(Vec::new());
    h.step(Vec::new());
    // Click "W" (Walk forwards), press G.
    h.click("W", 0);
    h.step(vec![egui::Event::Key {
        key: egui::Key::G,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }]);
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "G"), "{:?}", h.labels());
    h.click("💾 Save", 0);
    h.step(Vec::new());
    assert!(std::fs::read_to_string(idir.join("options.txt")).unwrap().contains("key_key.forward:key.keyboard.g\n"));
    // Resource packs: turn Extra.zip on.
    h.click("🎨 Resource packs", 0);
    h.step(Vec::new());
    h.click("⬅ Turn on", 0);
    // the window grows and re-centres over the next frames
    h.step(Vec::new());
    h.step(Vec::new());
    h.click("💾 Save", 0);
    h.step(Vec::new());
    let text = std::fs::read_to_string(idir.join("options.txt")).unwrap();
    assert!(text.contains("key_key.forward:key.keyboard.g\n"), "{text}");
    assert!(text.contains("key_key.jump:key.keyboard.space\n"));
    assert!(
        text.contains("resourcePacks:[\"vanilla\",\"file/Extra.zip\",\"file/mclaunch-skin-a.zip\"]"),
        "{text}"
    );
    assert!(text.starts_with("version:3955\nfov:0.0\n"), "other lines kept");
}

/// A real Paper server: installed, started, and its Performance tab gets
/// TPS, memory and player samples; the automatic TPS polls stay out of the
/// console. Needs the internet and Java 21:
/// `cargo test -p mclaunch -- --ignored --nocapture live_server_performance`
#[test]
#[ignore]
fn live_server_performance() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::with_network(dir.path(), &[], true);
    h.run_until(|app| !app.java_scanning && !app.java.is_empty());
    let cfg = mclaunch_server::ServerConfig {
        name: "Perf".into(),
        kind: mclaunch_server::ServerKind::Paper,
        mc_version: "1.21.1".into(),
        ram_mb: 1536,
        ..Default::default()
    };
    h.app.install_server(cfg, true);
    let start = Instant::now();
    while !(h.app.servers_ui.installing.is_empty() && h.app.servers.iter().any(|s| s.name == "Perf")) {
        assert!(start.elapsed() < Duration::from_secs(600), "install timed out");
        h.step(Vec::new());
        std::thread::sleep(Duration::from_millis(200));
    }
    let sdir = dir.path().join("servers/Perf");
    mclaunch_server::set_eula(&h.app.services().safe.clone(), &sdir, true).unwrap();
    // a free port, so another server on 25565 doesn't matter
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut props = mclaunch_server::read_properties(&sdir);
    props.set("server-port", &port.to_string());
    mclaunch_server::write_properties(&h.app.services().safe.clone(), &sdir, &props).unwrap();
    h.app.start_server("Perf");
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(300), "no samples: {:?}", h.app.server_logs.get("Perf").map(|l| l.iter().rev().take(15).cloned().collect::<Vec<_>>()));
        h.step(Vec::new());
        std::thread::sleep(Duration::from_millis(200));
        let Some(s) = h.app.running_servers.get("Perf") else { continue };
        if s.stats.tps.points.len() >= 2 && s.stats.memory_mb.points.len() >= 2 {
            break;
        }
    }
    let s = &h.app.running_servers["Perf"];
    println!("TPS {:?}, memory {:?} MB, players {:?}", s.stats.tps.last(), s.stats.memory_mb.last(), s.stats.players.last());
    assert!(s.stats.tps.last().unwrap() > 5.0);
    assert!(s.stats.memory_mb.last().unwrap() > 100.0);
    let log = &h.app.server_logs["Perf"];
    assert!(!log.iter().any(|l| l.contains("TPS from last")), "automatic polls are hidden: {log:?}");
    h.app.stop_server("Perf");
    let start = Instant::now();
    while h.app.running_servers.contains_key("Perf") && start.elapsed() < Duration::from_secs(60) {
        h.step(Vec::new());
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A class file whose constant pool names `classes` (enough for the
/// ModLoader dependency finder).
fn class_naming(classes: &[&str]) -> Vec<u8> {
    let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 50];
    out.extend(((classes.len() * 2 + 1) as u16).to_be_bytes());
    for c in classes {
        out.push(1);
        out.extend((c.len() as u16).to_be_bytes());
        out.extend(c.as_bytes());
    }
    for i in 0..classes.len() {
        out.push(7);
        out.extend(((i + 1) as u16).to_be_bytes());
    }
    out
}

#[test]
fn modloader_dependency_finder_card() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Old"]);
    h.app.instances[0].loader = mclaunch_core::LoaderKind::ModLoader;
    h.app.instances[0].mc_version = "1.2.5".into();
    let mods = dir.path().join("instances/Old/mods");
    std::fs::create_dir_all(&mods).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(mods.join("Planes.zip")).unwrap());
    z.start_file("mod_Planes.class", zip::write::SimpleFileOptions::default()).unwrap();
    std::io::Write::write_all(&mut z, &class_naming(&["mod_Planes", "BaseModMp", "PlayerBase"])).unwrap();
    z.finish().unwrap();
    h.click("🔌  Mods", 0);
    h.run_until(|app| app.mods_ui.loaded_for.is_some() && !app.mods_ui.loading);
    assert_eq!(h.app.mods_ui.installed.len(), 1, "ModLoader zips are listed");
    assert!(h.labels().iter().any(|l| l == "ModLoader dependency finder"), "{:?}", h.labels());
    h.click("🔍 Scan mods", 0);
    h.run_until(|app| app.mods_ui.mldeps.results.is_some());
    h.step(Vec::new());
    let labels = h.labels();
    assert!(labels.iter().any(|l| l == "Missing: ModLoaderMP, PlayerAPI"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "Modrinth ↗"), "ModLoaderMP is on Modrinth");
    assert_eq!(labels.iter().filter(|l| *l == "MCArchive ↗").count(), 2);
}

fn zip_file(path: &Path, entries: &[(&str, &[u8])]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (n, b) in entries {
        z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut z, b).unwrap();
    }
    z.finish().unwrap();
}

#[test]
fn jar_mods_add_order_and_turn_off() {
    use mclaunch_loaders::jarmods;
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Old"]);
    h.app.instances[0].loader = mclaunch_core::LoaderKind::ModLoader;
    h.app.instances[0].version_id = "1.2.5-ModLoader".into();
    h.app.instances[0].mc_version = "1.2.5".into();
    let paths = mclaunch_core::LauncherPaths::new(std::fs::canonicalize(dir.path()).unwrap());
    // the installed ModLoader version (vanilla + ModLoader)
    zip_file(&paths.version_jar("1.2.5-ModLoader"), &[("ModLoader.class", b"ml"), ("aaa.class", b"vanilla")]);
    std::fs::write(
        paths.version_json("1.2.5-ModLoader"),
        r#"{"id":"1.2.5-ModLoader","inheritsFrom":"1.2.5","downloads":{"client":{"sha1":"x","size":1,"url":""}}}"#,
    )
    .unwrap();
    let inst = paths.instance_dir("Old");
    // a jar mod left in mods/ (obfuscated game classes inside)
    zip_file(&inst.join("mods/ModLoaderMP.zip"), &[("BaseModMp.class", b"1"), ("dw.class", b"1")]);

    h.click("🔌  Mods", 0);
    h.run_until(|app| app.mods_ui.jarmods.report.is_some() && !app.mods_ui.jarmods.loading);
    h.step(Vec::new());
    let labels = h.labels();
    assert!(labels.iter().any(|l| l == "Jar mods"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "No jar mods yet."));
    assert!(labels.iter().any(|l| l == "➡ Move to Jar mods"), "jar mod in mods/ is offered a move");

    // Add two jar mods (as the file picker or a drop would).
    let src = dir.path().join("downloads");
    zip_file(&src.join("A.zip"), &[("aaa.class", b"A")]);
    zip_file(&src.join("B.zip"), &[("B/Jar/aaa.class", b"B"), ("B/Jar/bbb.class", b"B")]);
    h.app.import_jar_mods("Old", vec![src.join("A.zip"), src.join("B.zip")]);
    h.run_until(|app| {
        app.mods_ui.jarmods.report.as_ref().is_some_and(|r| r.mods.len() == 2)
            && matches!(app.mods_ui.jarmods.build, crate::views::jarmods::BuildState::Built { .. })
    });
    h.step(Vec::new());
    let built = jarmods::version_id("1.2.5-ModLoader", "Old");
    let jar = paths.version_jar(&built);
    let read = |name: &str| mclaunch_loaders::read_zip_entry(&jar, name).unwrap();
    assert_eq!(read("aaa.class").unwrap(), b"B", "B is last: it wins");
    assert!(h.labels().iter().any(|l| l.starts_with("A.zip and B.zip both replace 1 class")), "{:?}", h.labels());

    // ⬆ on B (the second row): B first, A wins.
    h.click("⬆", 1);
    h.run_until(|app| {
        app.mods_ui.jarmods.report.as_ref().is_some_and(|r| r.mods[0].name == "B.zip")
            && matches!(app.mods_ui.jarmods.build, crate::views::jarmods::BuildState::Built { .. })
    });
    let order: Vec<String> = jarmods::list(&inst).into_iter().map(|m| m.name).collect();
    assert_eq!(order, ["B.zip", "A.zip"]);
    assert_eq!(read("aaa.class").unwrap(), b"A");

    // Turn A off (the switch under its row): only B is merged.
    h.step(Vec::new());
    let row = h.find("A.zip")[0];
    let switch = *h.checkboxes.iter().find(|r| r.top() > row.top()).expect("A's switch");
    h.click_at(switch.center());
    h.run_until(|app| {
        app.mods_ui.jarmods.report.as_ref().is_some_and(|r| r.mods.iter().any(|m| m.name == "A.zip" && !m.enabled))
            && matches!(app.mods_ui.jarmods.build, crate::views::jarmods::BuildState::Built { .. })
    });
    assert!(inst.join("jarmods/A.zip.disabled").is_file());
    assert_eq!(read("aaa.class").unwrap(), b"B");
    assert_eq!(read("ModLoader.class").unwrap(), b"ml", "ModLoader underneath");
    // the shared ModLoader jar is untouched
    let shared = mclaunch_loaders::read_zip_entry(&paths.version_jar("1.2.5-ModLoader"), "aaa.class").unwrap();
    assert_eq!(shared.unwrap(), b"vanilla");
}

#[test]
fn guided_server_setup_makes_a_void_server() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &[]);
    h.click("🖥  Servers", 0);
    h.step(Vec::new());
    let mut dlg = crate::views::server_new::NewServerDialog::new(&h.app);
    dlg.mc = "1.21.1".into();
    dlg.name = "Sky Friends".into();
    h.app.servers_ui.new_dialog = Some(dlg);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "What kind of server?"), "{:?}", h.labels());
    h.click("Next ▶", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "Pick a game mode"));
    h.click("Void", 0);
    h.step(Vec::new());
    assert_eq!(h.app.servers_ui.new_dialog.as_ref().unwrap().mode, mclaunch_server::presets::GameMode::Void);
    h.click("Next ▶", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "Who plays?"));
    h.click("Next ▶", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "Name it and start"));
    // Create stays off until the EULA is accepted
    h.click("✔ Create server", 0);
    h.step(Vec::new());
    assert!(h.app.servers_ui.new_dialog.is_some());
    h.click("I accept the", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    h.click("✔ Create server", 0);
    h.step(Vec::new());
    assert!(h.app.servers_ui.new_dialog.is_none(), "created");
    let server = std::fs::canonicalize(dir.path()).unwrap().join("servers/Sky Friends");
    let props = std::fs::read_to_string(server.join("server.properties")).unwrap();
    assert!(props.contains("level-type=minecraft:flat"), "{props}");
    assert!(props.contains("spawn-protection=0"));
    assert!(props.contains("\"biome\":\"minecraft:the_void\""), "{props}");
    assert!(server.join("world/datapacks/mclaunch-void/pack.mcmeta").is_file());
    assert!(std::fs::read_to_string(server.join("eula.txt")).unwrap().contains("eula=true"));
    assert!(h.app.servers.iter().any(|s| s.name == "Sky Friends" && s.kind == mclaunch_server::ServerKind::Paper));
    assert!(h.app.servers_ui.start_after_install.contains("Sky Friends"));
}

#[test]
fn guided_new_instance_steps() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &[]);
    h.click("📦  Instances", 0);
    h.step(Vec::new());
    let mut d = crate::views::instances::InstanceDialog::new_instance(&h.app, None);
    d.cfg.version_id = "1.21.1".into();
    d.cfg.mc_version = "1.21.1".into();
    d.cfg.name = "Block Life".into();
    h.app.instance_dialog = Some(d);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "Which Minecraft?"), "{:?}", h.labels());
    h.click("Next ▶", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "Start with a world?"));
    h.click("Void", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    // the world needs the EULA before going on
    h.click("Next ▶", 0);
    h.step(Vec::new());
    assert_eq!(h.app.instance_dialog.as_ref().unwrap().setup.as_ref().unwrap().step, 1);
    assert!(h.labels().iter().any(|l| l.contains("Accept the Minecraft EULA")), "{:?}", h.labels());
    h.click("I accept the", 0);
    h.step(Vec::new());
    h.click("Next ▶", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l == "Name it"));
    let setup = h.app.instance_dialog.as_ref().unwrap().setup.clone().unwrap();
    assert_eq!(setup.world, Some(mclaunch_server::presets::GameMode::Void));
    assert_eq!(setup.world_name, "Void world");
    h.click("✔ Create instance", 0);
    h.step(Vec::new());
    assert!(h.app.instance_dialog.is_none(), "created");
    // saved right away; the world is made in the background (offline here)
    h.run_until(|app| app.instances.iter().any(|i| i.name == "Block Life"));

    // Editing an instance has no setup (no worlds for existing instances).
    let cfg = h.app.instances.iter().find(|i| i.name == "Block Life").unwrap().clone();
    assert!(crate::views::instances::InstanceDialog::edit(&cfg).setup.is_none());
}

/// A new 1.21.1 instance with a Void world, made for real (Mojang's
/// server, system Java 21). `MCLAUNCH_IT_ROOT` keeps the launcher folder.
/// `cargo test -p mclaunch -- --ignored --nocapture live_new_instance_world`
#[test]
#[ignore]
fn live_new_instance_world() {
    let keep = std::env::var_os("MCLAUNCH_IT_ROOT").map(std::path::PathBuf::from);
    let tmp = tempfile::tempdir().unwrap();
    let root = keep.clone().unwrap_or_else(|| tmp.path().to_path_buf());
    std::fs::create_dir_all(&root).unwrap();
    let mut h = Harness::with_network(&root, &[], true);
    h.run_until(|app| !app.java_scanning && !app.java.is_empty());
    let mut d = crate::views::instances::InstanceDialog::new_instance(&h.app, None);
    d.cfg.version_id = "1.21.1".into();
    d.cfg.mc_version = "1.21.1".into();
    d.cfg.name = "Void 1.21.1".into();
    let mut st = d.setup.clone().unwrap();
    st.world = Some(mclaunch_server::presets::GameMode::Void);
    st.world_name = "Void".into();
    st.eula = true;
    h.app.create_instance_with_setup(d.cfg.clone(), st);
    let world = std::fs::canonicalize(&root).unwrap().join("instances/Void 1.21.1/saves/Void");
    let start = std::time::Instant::now();
    while !world.join("level.dat").is_file() && start.elapsed().as_secs() < 600 {
        h.step(Vec::new());
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    for _ in 0..20 {
        h.step(Vec::new());
    }
    assert!(world.join("level.dat").is_file(), "no world made");
    assert!(world.join("datapacks/mclaunch-void/pack.mcmeta").is_file());
    assert!(world.join("region").is_dir() || world.join("dimensions").is_dir() || world.join("entities").is_dir());
    println!("made {}", world.display());
}

#[test]
fn play_screen_join_as_character_and_cape() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    // a skin and a cape in the library
    std::fs::create_dir_all(root.join("skins")).unwrap();
    std::fs::create_dir_all(root.join("capes")).unwrap();
    let skin = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 120, 60, 255]));
    skin.save(root.join("skins/Knight.png")).unwrap();
    let cape = image::RgbaImage::from_pixel(64, 32, image::Rgba([180, 20, 30, 255]));
    cape.save(root.join("capes/Royal.png")).unwrap();
    let mut h = Harness::new(&root, &["Alpha"]);
    h.app.select_instance("Alpha");
    for _ in 0..4 {
        h.step(Vec::new());
    }
    assert!(h.labels().iter().any(|l| l == "Join as"), "{:?}", h.labels());
    // the drop-down right of a row label
    let open_combo = |h: &mut Harness, row: &str| {
        let r = h.find(row)[0];
        h.click_at(egui::pos2(r.right() + 80.0, r.center().y));
        h.step(Vec::new());
    };
    // pick the character
    open_combo(&mut h, "Character");
    h.click("Knight  (classic)", 0);
    h.step(Vec::new());
    assert_eq!(h.app.config.play_skin, "Knight");
    // pick the cape
    open_combo(&mut h, "Cape / elytra");
    h.click("Royal", 0);
    h.step(Vec::new());
    assert_eq!(h.app.config.play_cape, "Royal");
    // saved for the next start
    let saved = std::fs::read_to_string(root.join("config.toml")).unwrap();
    assert!(saved.contains("play_cape = \"Royal\"") && saved.contains("play_skin = \"Knight\""), "{saved}");
    // the characters gallery opens from the Play screen
    h.click("🎭 Characters…", 0);
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(h.labels().iter().any(|l| l.contains("Characters")), "{:?}", h.labels());
}

#[test]
fn community_mode_picker_shows_the_chosen_pack() {
    use mclaunch_loaders::community::{Candidate, Feature, Found, Special};
    use mclaunch_loaders::content::ContentVersion;
    use mclaunch_loaders::mods::{ModFile, ProjectRef, Source};
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &[]);
    h.click("🖥  Servers", 0);
    h.step(Vec::new());
    let cand = |title: &str, features: &[Feature], downloads: u64| Candidate {
        source: Source::Modrinth,
        id: title.to_lowercase(),
        slug: title.to_lowercase(),
        title: title.into(),
        author: "tastybento".into(),
        description: "A OneBlock plugin".into(),
        downloads,
        updated: "2026-11-22T10:00:00Z".into(),
        page: "https://modrinth.com/plugin/x".into(),
        features: features.to_vec(),
        client_side: "unsupported".into(),
        version: Some(ContentVersion {
            file: ModFile {
                project: ProjectRef { source: Source::Modrinth, id: "x".into(), title: title.into() },
                version_id: "v".into(),
                version: "1.19.0".into(),
                file_name: "x.jar".into(),
                urls: vec![],
                sha1: None,
                size: None,
                deps: vec![],
                page: String::new(),
            },
            game_versions: vec!["1.21.4".into()],
            loaders: vec!["paper".into()],
            release: true,
        }),
    };
    let mut dlg = crate::views::server_new::NewServerDialog::new(&h.app);
    dlg.mc = "1.21.4".into();
    dlg.step = 1;
    let t = crate::views::server_new::target(dlg.kind).unwrap();
    // what the search found (offline here), as the window keeps it
    let found = Found {
        candidates: vec![
            cand("OneBlock (AOneBlock)", &[Feature::PerPlayer, Feature::Progression, Feature::Quests, Feature::Teams], 26_000),
            cand("OneBlock", &[Feature::PerPlayer, Feature::Teams], 258_000),
        ],
        notes: vec![],
    };
    dlg.community.special = Some(Special::OneBlock);
    h.app.servers_ui.new_dialog = Some(dlg);
    // the window starts its searches: offline here, they say so
    h.step(Vec::new());
    h.run_until(|app| {
        let st = &app.servers_ui.new_dialog.as_ref().unwrap().community;
        st.found.is_some() && st.avail.values().all(|a| a.is_some())
    });
    h.step(Vec::new());
    let offline = h.labels();
    assert!(
        offline.iter().any(|l| l.contains("needs the internet") && l.contains("nothing was set up")),
        "{offline:?}"
    );
    // what an online search found
    {
        let st = &mut h.app.servers_ui.new_dialog.as_mut().unwrap().community;
        st.found = Some(Ok(found));
        st.avail.insert(Special::OneBlock, Some(Ok(2)));
        st.avail.insert(Special::Bingo, Some(Err("Nothing for Minecraft 1.21.4 as a plugin".into())));
    }
    h.step(Vec::new());
    h.step(Vec::new());
    let labels = h.labels();
    assert!(labels.iter().any(|l| l == "★ Best match:"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "OneBlock (AOneBlock)"));
    assert!(labels.iter().any(|l| l == "Why: islands or worlds per player, phases or progression, quests or challenges, teams"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "Other results"));
    assert!(labels.iter().any(|l| l == "Nothing for Minecraft 1.21.4 as a plugin"), "greyed with the reason");
    assert!(labels.iter().any(|l| l.starts_with("by tastybento")));
    // pick the other result
    // scroll down to the results and pick the other one by its name (the
    // lowest "OneBlock" on screen: the card above has the same name)
    let centre = h.find("Pick a game mode")[0].center_bottom() + egui::vec2(0.0, 120.0);
    for _ in 0..6 {
        h.step(vec![
            egui::Event::PointerMoved(centre),
            egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -200.0), modifiers: egui::Modifiers::NONE },
        ]);
    }
    h.step(Vec::new());
    let other = h.find("OneBlock").into_iter().max_by(|a, b| a.top().total_cmp(&b.top())).unwrap();
    h.click_at(other.center());
    h.step(Vec::new());
    let st = &h.app.servers_ui.new_dialog.as_ref().unwrap().community;
    assert_eq!(st.candidate().unwrap().title, "OneBlock");
    assert!(st.problem(Some(&t), "1.21.4", false).is_none());
    // the plain modes aren't picked while a community mode is
    assert!(labels.iter().any(|l| l == "Community modes"));
}

#[test]
fn modloader_mods_are_set_up_automatically() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Old"]);
    h.app.instances[0].loader = mclaunch_core::LoaderKind::ModLoader;
    h.app.instances[0].version_id = "1.2.5-ModLoader".into();
    h.app.instances[0].mc_version = "1.2.5".into();
    let root = std::fs::canonicalize(dir.path()).unwrap();
    let inst = root.join("instances/Old");
    let src = root.join("downloads");
    let class = |n: &str| {
        let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 50, 0, 3, 1];
        out.extend((n.len() as u16).to_be_bytes());
        out.extend(n.as_bytes());
        out.extend([7, 0, 1]);
        out
    };
    zip_file(&src.join("Gaia.zip"), &[("mod_Gaia.class", &class("mod_Gaia"))]);
    zip_file(&src.join("ModLoaderMP.zip"), &[("BaseModMp.class", &class("BaseModMp")), ("adl.class", &class("adl"))]);
    zip_file(&src.join("BTW.zip"), &[("BTWConfig.txt", b"fcCrucibleID=253\n"), ("MINECRAFT-JAR/mod_FCBetterThanWolves.class", &class("mod_FCBetterThanWolves")), ("MINECRAFT-JAR/abc.class", &class("abc"))]);
    h.click("🔌  Mods", 0);
    h.run_until(|app| app.mods_ui.loaded_for.is_some() && !app.mods_ui.loading);
    // "+ Import from computer…" (or a drop) on a ModLoader instance
    h.app.import_mod_jars(vec![src.join("Gaia.zip"), src.join("ModLoaderMP.zip"), src.join("BTW.zip")]);
    h.run_until(|app| app.mods_ui.jarmods.last_setup.is_some());
    h.step(Vec::new());
    h.step(Vec::new());
    assert!(inst.join("mods/Gaia.zip").is_file());
    assert!(inst.join("BTWConfig.txt").is_file());
    let order: Vec<String> = mclaunch_loaders::jarmods::list(&inst).into_iter().map(|m| m.name).collect();
    assert_eq!(order, ["ModLoaderMP.zip", "BTW.zip"], "the library first");
    let labels = h.labels();
    assert!(labels.iter().any(|l| l == "✔ Set up automatically"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "• ModLoaderMP.zip → Jar mods (a library: merged first)"), "{labels:?}");
    assert!(labels.iter().any(|l| l == "• Gaia.zip → mods/"));
    assert!(labels.iter().any(|l| l.starts_with("• BTWConfig.txt → the game folder")));
}

#[test]
fn a_block_id_clash_closes_the_game_to_fix_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = Harness::new(dir.path(), &["Old"]);
    let kill = std::sync::Arc::new(tokio::sync::Notify::new());
    h.app.game = Some(crate::game::RunningGame {
        instance: "Old".into(),
        version: "1.2.5-ModLoader".into(),
        kill: kill.clone(),
        started: std::time::Instant::now(),
        pid: None,
        modloader: true,
        id_clash: None,
    });
    h.app.push_log(mclaunch_launch::LogLine::plain(
        "Caused by: java.lang.IllegalArgumentException: Slot 253 is already occupied by FCBlockCrucible@277b6cae when adding BlockPhilosiumPalladiumOre@6ee3e2fa",
        true,
    ));
    let clash = h.app.game.as_ref().unwrap().id_clash.clone().expect("seen");
    assert_eq!((clash.id, clash.occupant.as_str()), (253, "FCBlockCrucible"));
    assert!(h.app.game_log.iter().any(|l| l.text.starts_with("Block ID clash: FCBlockCrucible and BlockPhilosiumPalladiumOre both want ID 253")));
    // the game was asked to close (a waiting notified() returns at once)
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    let closed = rt.block_on(async { tokio::time::timeout(std::time::Duration::from_millis(200), kill.notified()).await.is_ok() });
    assert!(closed);
}
