//! Browse: resource packs, data packs, shader packs, modpacks and server
//! plugins from Modrinth or CurseForge, or imported from the computer.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use eframe::egui::{self, Align, Layout, RichText, Ui};
use mclaunch_core::{human_bytes, LoaderKind};
use mclaunch_loaders::content::{self, Added, ContentFilter, ContentKind, ContentVersion, LocalItem};
use mclaunch_loaders::mods::{ProjectRef, SearchHit, Source};
use mclaunch_loaders::Loaders;
use mclaunch_server::ServerKind;

use crate::app::{McApp, Screen, ToastKind};
use crate::backend::JobDone;
use crate::skinpack::{era_for, Era};
use crate::views::settings::open_path;
use crate::widgets;

pub struct VersionsDialog {
    kind: ContentKind,
    project: ProjectRef,
    list: Option<Vec<ContentVersion>>,
    error: Option<String>,
    show_all: bool,
}

pub struct ContentUi {
    /// The Mods tab is shown (it uses the Mods screen's search and install).
    pub mods: bool,
    pub kind: ContentKind,
    source: Source,
    query: String,
    /// Only show what fits the target's Minecraft version (and loader).
    match_target: bool,
    results: Vec<SearchHit>,
    searching: bool,
    /// Kind/source/query/filter of the shown results.
    shown_for: Option<String>,
    error: Option<String>,
    instance: Option<String>,
    world: Option<String>,
    /// Data packs: install into a server's world instead of an instance's.
    datapack_server: bool,
    server: Option<String>,
    cf_project: String,
    versions: Option<VersionsDialog>,
    /// Projects being installed, with their job (for the progress bar).
    pub installing: HashMap<String, crate::backend::JobId>,
    installed: Vec<LocalItem>,
    installed_dir: Option<PathBuf>,
    confirm_remove: Option<PathBuf>,
    eras: HashMap<String, Era>,
}

impl Default for ContentUi {
    fn default() -> Self {
        Self {
            mods: true,
            kind: ContentKind::ResourcePack,
            source: Source::Modrinth,
            query: String::new(),
            match_target: true,
            results: Vec::new(),
            searching: false,
            shown_for: None,
            error: None,
            instance: None,
            world: None,
            datapack_server: false,
            server: None,
            cf_project: String::new(),
            versions: None,
            installing: HashMap::new(),
            installed: Vec::new(),
            installed_dir: None,
            confirm_remove: None,
            eras: HashMap::new(),
        }
    }
}

/// Where the current kind installs and which versions fit.
#[derive(Clone)]
struct Target {
    dir: Option<PathBuf>,
    filter: ContentFilter,
    label: String,
    /// Why nothing can be installed right now.
    blocked: Option<String>,
}

fn worlds(instance_dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(instance_dir.join("saves")) else {
        return Vec::new();
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().join("level.dat").is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort_by_key(|s| s.to_lowercase());
    v
}

fn server_supports_plugins(kind: ServerKind) -> bool {
    matches!(kind, ServerKind::Paper | ServerKind::Purpur | ServerKind::Folia | ServerKind::Spigot)
}

impl McApp {
    fn content_era(&mut self, mc: &str) -> Era {
        if let Some(e) = self.content_ui.eras.get(mc) {
            return *e;
        }
        let era = mclaunch_core::version::load_resolved(&self.services().paths, mc)
            .ok()
            .and_then(|r| r.merged.release_time)
            .map(|t| era_for(&t))
            .unwrap_or(Era::NineSkins);
        // only remember versions that are installed (otherwise retry later)
        if self.services().paths.version_json(mc).is_file() {
            self.content_ui.eras.insert(mc.to_string(), era);
        }
        era
    }

    fn content_target(&mut self) -> Target {
        let kind = self.content_ui.kind;
        let paths = self.services().paths.clone();
        let none = |label: &str, why: &str| Target {
            dir: None,
            filter: ContentFilter::default(),
            label: label.to_string(),
            blocked: Some(why.to_string()),
        };
        match kind {
            ContentKind::Modpack => Target {
                dir: None,
                filter: ContentFilter::default(),
                label: "a new instance".into(),
                blocked: None,
            },
            ContentKind::Plugin => {
                let Some(srv) = self
                    .servers
                    .iter()
                    .find(|s| Some(&s.name) == self.content_ui.server.as_ref())
                    .cloned()
                else {
                    return none("no server", "Create a Paper, Purpur, Folia or Spigot server on the Servers tab first.");
                };
                if !server_supports_plugins(srv.kind) {
                    return none(
                        &srv.name,
                        &format!("{} servers don't load plugins. Use a Paper, Purpur, Folia or Spigot server.", srv.kind.label()),
                    );
                }
                Target {
                    dir: Some(srv.dir(&paths).join("plugins")),
                    filter: ContentFilter {
                        mc: Some(srv.mc_version.clone()),
                        loaders: content::plugin_loaders(srv.kind.label()),
                    },
                    label: format!("{} ({} {})", srv.name, srv.kind.label(), srv.mc_version),
                    blocked: None,
                }
            }
            ContentKind::DataPack if self.content_ui.datapack_server => {
                let Some(srv) = self
                    .servers
                    .iter()
                    .find(|s| Some(&s.name) == self.content_ui.server.as_ref())
                    .cloned()
                else {
                    return none("no server", "Create a server on the Servers tab first.");
                };
                let dir = srv.dir(&paths);
                let level = mclaunch_server::read_properties(&dir)
                    .get("level-name")
                    .unwrap_or("world")
                    .to_string();
                Target {
                    dir: Some(dir.join(&level).join("datapacks")),
                    filter: ContentFilter {
                        mc: Some(srv.mc_version.clone()),
                        loaders: content::kind_loaders(kind),
                    },
                    label: format!("{} › {level}", srv.name),
                    blocked: None,
                }
            }
            _ => {
                let Some(inst) = self
                    .instances
                    .iter()
                    .find(|i| Some(&i.name) == self.content_ui.instance.as_ref())
                    .cloned()
                else {
                    return none("no instance", "Create an instance first.");
                };
                let dir = inst.dir(&paths);
                let mc = Some(inst.mc_version.clone());
                match kind {
                    ContentKind::ResourcePack => {
                        let era = self.content_era(&inst.mc_version);
                        let folder = if era == Era::TexturePack { "texturepacks" } else { "resourcepacks" };
                        Target {
                            dir: Some(dir.join(folder)),
                            filter: ContentFilter { mc, loaders: Vec::new() },
                            label: format!("{} › {folder}/", inst.name),
                            blocked: (era == Era::Unsupported)
                                .then(|| format!("Minecraft {} is older than resource packs.", inst.mc_version)),
                        }
                    }
                    ContentKind::ShaderPack => Target {
                        dir: Some(dir.join("shaderpacks")),
                        filter: ContentFilter {
                            mc,
                            // Iris/Oculus and OptiFine packs (not core-shader resource packs)
                            loaders: vec!["iris".into(), "optifine".into()],
                        },
                        label: format!("{} › shaderpacks/", inst.name),
                        blocked: None,
                    },
                    _ => {
                        let ws = worlds(&dir);
                        let world = self
                            .content_ui
                            .world
                            .clone()
                            .filter(|w| ws.contains(w))
                            .or_else(|| ws.first().cloned());
                        self.content_ui.world = world.clone();
                        match world {
                            Some(w) => Target {
                                dir: Some(dir.join("saves").join(&w).join("datapacks")),
                                filter: ContentFilter { mc, loaders: content::kind_loaders(kind) },
                                label: format!("{} › {w}", inst.name),
                                blocked: None,
                            },
                            None => none(
                                &inst.name,
                                "This instance has no worlds yet. Create a world in game, then come back.",
                            ),
                        }
                    }
                }
            }
        }
    }

    /// The filter used for search and for picking the version to install.
    fn content_filter(&self, t: &Target) -> ContentFilter {
        if self.content_ui.match_target {
            t.filter.clone()
        } else {
            // always keep the loaders that decide what *kind* of file it is
            ContentFilter {
                mc: None,
                loaders: match self.content_ui.kind {
                    ContentKind::DataPack | ContentKind::Plugin | ContentKind::ShaderPack => t.filter.loaders.clone(),
                    _ => Vec::new(),
                },
            }
        }
    }

    fn content_search(&mut self, t: &Target) {
        let filter = self.content_filter(t);
        let (kind, source, query, key) = (
            self.content_ui.kind,
            self.content_ui.source,
            self.content_ui.query.clone(),
            self.config.curseforge_key(),
        );
        self.content_ui.searching = true;
        self.content_ui.error = None;
        self.content_ui.shown_for = Some(format!("{kind:?}|{source:?}|{filter:?}"));
        let svc = self.services().clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let l = Loaders::new(svc.installer());
            let res = content::search(&l, key.as_deref(), source, kind, &query, &filter).await;
            b.apply(move |app| {
                app.content_ui.searching = false;
                if app.content_ui.kind != kind {
                    return;
                }
                match res {
                    Ok(hits) => app.content_ui.results = hits,
                    Err(e) => {
                        app.content_ui.results.clear();
                        app.content_ui.error = Some(e.to_string());
                    }
                }
            });
        });
    }

    pub(crate) fn content_open_versions(&mut self, project: ProjectRef) {
        let kind = self.content_ui.kind;
        self.content_ui.versions = Some(VersionsDialog {
            kind,
            project: project.clone(),
            list: None,
            error: None,
            show_all: !self.content_ui.match_target,
        });
        let key = self.config.curseforge_key();
        let svc = self.services().clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let l = Loaders::new(svc.installer());
            let res = content::list_versions(&l, key.as_deref(), kind, &project).await;
            b.apply(move |app| {
                if let Some(d) = &mut app.content_ui.versions {
                    if d.project == project {
                        match res {
                            Ok(v) => d.list = Some(v),
                            Err(e) => d.error = Some(e.to_string()),
                        }
                    }
                }
            });
        });
    }

    /// Install the best version of a project (or `version`) into the target.
    pub(crate) fn content_install(&mut self, project: ProjectRef, version: Option<ContentVersion>) {
        let t = self.content_target();
        if let Some(why) = &t.blocked {
            self.toast(ToastKind::Error, why.clone());
            return;
        }
        let kind = self.content_ui.kind;
        let filter = self.content_filter(&t);
        let key = self.config.curseforge_key();
        let id = format!("{:?}:{}", project.source, project.id);
        if self.content_ui.installing.contains_key(&id) {
            return;
        }
        let title = if project.title.is_empty() { project.id.clone() } else { project.title.clone() };
        let dir = t.dir.clone();
        let label = t.label.clone();
        let id_for_map = id.clone();
        let job = self.backend.job(format!("Installing {title}"), move |j| async move {
            let res: anyhow::Result<(PathBuf, ContentVersion)> = async {
                let l = Loaders::new(j.services.installer());
                let v = match version {
                    Some(v) => v,
                    None => {
                        let list = content::list_versions(&l, key.as_deref(), kind, &project).await?;
                        content::pick_best(&list, &filter).cloned().ok_or_else(|| {
                            anyhow::anyhow!(
                                "{title} has no version for {}{}. Try \"Versions…\" or untick \"Only show what fits\".",
                                filter.mc.as_deref().unwrap_or("this target"),
                                if filter.loaders.is_empty() { String::new() } else { format!(" ({})", filter.loaders.join("/")) }
                            )
                        })?
                    }
                };
                let path = content::download(&l, kind, &v, &filter, &j.progress).await?;
                Ok((path, v))
            }
            .await;
            let id2 = id.clone();
            j.backend.apply(move |app| {
                app.content_ui.installing.remove(&id2);
            });
            let (path, v) = res?;
            if kind == ContentKind::Modpack {
                return Ok(JobDone::quiet().then(move |app| {
                    app.screen = Screen::Modpacks;
                    app.open_modpack(path);
                }));
            }
            let dir = dir.expect("target folder");
            let safe = j.services.safe.clone();
            let name = v.file.file_name.clone();
            let added = tokio::task::spawn_blocking(move || content::add_file(&safe, &path, &dir, &name)).await??;
            let msg = match added {
                Added::Added(_) => format!("{} {} added to {label}", v.file.project.title, v.file.version),
                Added::AlreadyThere(_) => format!("{} is already in {label}", v.file.file_name),
            };
            Ok(JobDone::msg(msg).then(|app| app.content_ui.installed_dir = None))
        });
        self.content_ui.installing.insert(id_for_map, job);
    }

    fn content_pick_files(&mut self) {
        let kind = self.content_ui.kind;
        if kind == ContentKind::Modpack {
            self.pick_modpack();
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(format!("Import {}", kind.label().to_lowercase()))
            .add_filter(kind.label(), kind.extensions())
            .pick_files();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            if let Some(files) = dialog.await {
                let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
                b.apply(move |app| app.content_import(paths));
            }
        });
    }

    pub fn content_import(&mut self, files: Vec<PathBuf>) {
        let t = self.content_target();
        let kind = self.content_ui.kind;
        let (Some(dir), None) = (t.dir.clone(), t.blocked.clone()) else {
            let why = t.blocked.unwrap_or_else(|| "Pick where to install first".into());
            self.toast(ToastKind::Error, why);
            return;
        };
        let safe = self.services().safe.clone();
        for f in files {
            let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let res = content::validate(kind, &f).and_then(|()| {
                content::add_file(&safe, &f, &dir, &name).map_err(|e| e.to_string())
            });
            match res {
                Ok(Added::Added(_)) => self.toast(ToastKind::Success, format!("Added {name} to {}", t.label)),
                Ok(Added::AlreadyThere(_)) => self.toast(ToastKind::Info, format!("{name} is already there")),
                Err(e) => self.toast(ToastKind::Error, format!("{name}: {e}")),
            }
        }
        self.content_ui.installed_dir = None;
    }
}

pub fn show(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    app.details_dev_aid();
    if app.details_ui.page.is_some() {
        crate::views::details::show(app, ui);
        return;
    }
    // defaults for the targets
    if app.content_ui.instance.as_ref().is_none_or(|n| !app.instances.iter().any(|i| &i.name == n)) {
        app.content_ui.instance = app.selected_instance().map(|i| i.name.clone());
    }
    if app.content_ui.server.as_ref().is_none_or(|n| !app.servers.iter().any(|s| &s.name == n)) {
        let plugin_first = app.servers.iter().find(|s| server_supports_plugins(s.kind)).or(app.servers.first());
        app.content_ui.server = plugin_first.map(|s| s.name.clone());
    }

    ui.horizontal(|ui| {
        widgets::pixel_heading(ui, "Browse", 16.0);
        ui.label(widgets::dim("from Modrinth and CurseForge, or your computer", &pal));
    });
    ui.add_space(8.0);
    // kind tabs
    ui.horizontal(|ui| {
        {
            let selected = app.content_ui.mods;
            let text = RichText::new("Mods").size(15.0).color(if selected { pal.accent_text } else { pal.text });
            if ui
                .add(egui::Button::new(text).fill(if selected { pal.accent } else { pal.panel_hi }).min_size(egui::vec2(0.0, 30.0)))
                .clicked()
            {
                app.content_ui.mods = true;
            }
        }
        for k in ContentKind::ALL {
            let selected = !app.content_ui.mods && app.content_ui.kind == k;
            let text = RichText::new(k.label()).size(15.0).color(if selected { pal.accent_text } else { pal.text });
            if ui
                .add(egui::Button::new(text).fill(if selected { pal.accent } else { pal.panel_hi }).min_size(egui::vec2(0.0, 30.0)))
                .clicked()
                && !selected
            {
                app.content_ui.mods = false;
                app.content_ui.kind = k;
                app.content_ui.results.clear();
                app.content_ui.shown_for = None;
                app.content_ui.error = None;
                app.content_ui.installed_dir = None;
            }
        }
    });
    ui.add_space(8.0);
    if app.content_ui.mods {
        crate::views::mods::show_browse(app, ui);
        return;
    }

    let target = target_bar(app, ui);
    ui.add_space(8.0);

    // search bar
    let mut search = false;
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("content_source")
            .selected_text(app.content_ui.source.label())
            .width(110.0)
            .show_ui(ui, |ui| {
                for s in [Source::Modrinth, Source::CurseForge] {
                    if ui.selectable_value(&mut app.content_ui.source, s, s.label()).clicked() {
                        search = true;
                    }
                }
            });
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.content_ui.query)
                .hint_text(format!("Search {}…", app.content_ui.kind.label().to_lowercase()))
                .desired_width(280.0),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            search = true;
        }
        if ui.button("🔎 Search").clicked() {
            search = true;
        }
        if app.content_ui.kind != ContentKind::Modpack {
            let mc = target.filter.mc.clone().unwrap_or_default();
            if ui
                .checkbox(&mut app.content_ui.match_target, format!("Only show what fits {mc}"))
                .changed()
            {
                search = true;
            }
        }
        if app.content_ui.searching {
            ui.spinner();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button("+ Import from computer…")
                .on_hover_text(format!("Add {} files you downloaded", app.content_ui.kind.singular()))
                .clicked()
            {
                app.content_pick_files();
            }
        });
    });
    // first visit or a different kind/target: search again (Modrinth only,
    // CurseForge waits for the button since it may need a key)
    let key = format!(
        "{:?}|{:?}|{:?}",
        app.content_ui.kind,
        app.content_ui.source,
        app.content_filter(&target)
    );
    let stale = app.content_ui.shown_for.as_deref() != Some(key.as_str());
    let can_list = app.content_ui.source == Source::Modrinth || app.config.curseforge_key().is_some();
    if stale && !app.content_ui.searching && app.content_ui.shown_for.is_some() {
        // a different kind/source/target: drop results that no longer apply
        app.content_ui.results.clear();
    }
    if !app.content_ui.searching && (search || (stale && can_list)) {
        app.content_search(&target);
    }
    if app.content_ui.source == Source::CurseForge {
        cf_by_id(app, ui);
    }
    ui.add_space(6.0);

    let avail = ui.available_height();
    let show_installed = target.dir.is_some();
    ui.horizontal_top(|ui| {
        let w = if show_installed { ui.available_width() - 320.0 } else { ui.available_width() };
        ui.allocate_ui_with_layout(egui::vec2(w, avail), Layout::top_down(Align::Min), |ui| {
            ui.set_max_width(w);
            results(app, ui, &target);
        });
        if show_installed {
            ui.allocate_ui_with_layout(egui::vec2(310.0, avail), Layout::top_down(Align::Min), |ui| {
                installed_panel(app, ui, &target);
            });
        }
    });

    versions_dialog(app, ui.ctx(), &target);
    remove_dialog(app, ui.ctx());
}

fn target_bar(app: &mut McApp, ui: &mut Ui) -> Target {
    let pal = app.pal;
    let kind = app.content_ui.kind;
    widgets::card(ui, &pal, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Install into").strong());
            match kind {
                ContentKind::Modpack => {
                    ui.label("a new instance (the pack's Minecraft version and loader are set up for you)");
                }
                ContentKind::Plugin => server_combo(app, ui, true),
                ContentKind::DataPack => {
                    ui.selectable_value(&mut app.content_ui.datapack_server, false, "Instance world");
                    ui.selectable_value(&mut app.content_ui.datapack_server, true, "Server world");
                    if app.content_ui.datapack_server {
                        server_combo(app, ui, false);
                    } else {
                        instance_combo(app, ui);
                        let dir = app
                            .content_ui
                            .instance
                            .as_ref()
                            .map(|n| app.services().paths.instance_dir(n));
                        let ws = dir.map(|d| worlds(&d)).unwrap_or_default();
                        if !ws.is_empty() {
                            let cur = app.content_ui.world.clone().unwrap_or_default();
                            egui::ComboBox::from_id_salt("content_world")
                                .selected_text(if cur.is_empty() { "World".into() } else { format!("🌍 {cur}") })
                                .show_ui(ui, |ui| {
                                    for w in ws {
                                        let sel = Some(&w) == app.content_ui.world.as_ref();
                                        if ui.selectable_label(sel, &w).clicked() {
                                            app.content_ui.world = Some(w);
                                            app.content_ui.installed_dir = None;
                                        }
                                    }
                                });
                        }
                    }
                }
                _ => instance_combo(app, ui),
            }
        });
        let t = app.content_target();
        if let Some(why) = &t.blocked {
            ui.label(RichText::new(format!("⚠ {why}")).color(pal.warn));
        } else if let Some(dir) = &t.dir {
            ui.label(widgets::dim(format!("Files go to {}", dir.display()), &pal));
        }
        if kind == ContentKind::ShaderPack {
            shader_hint(app, ui);
        }
        if kind == ContentKind::DataPack {
            ui.label(widgets::dim("Data packs load when the world is opened (or run /reload).", &pal));
        }
        t
    })
}

fn instance_combo(app: &mut McApp, ui: &mut Ui) {
    let cur = app.content_ui.instance.clone().unwrap_or_else(|| "No instance".into());
    egui::ComboBox::from_id_salt("content_instance")
        .selected_text(format!("📦 {cur}"))
        .width(220.0)
        .show_ui(ui, |ui| {
            for i in &app.instances {
                let sel = Some(&i.name) == app.content_ui.instance.as_ref();
                let loader = if i.loader == LoaderKind::Vanilla { String::new() } else { format!(" · {:?}", i.loader) };
                if ui.selectable_label(sel, format!("{} ({}{loader})", i.name, i.mc_version)).clicked() {
                    app.content_ui.instance = Some(i.name.clone());
                    app.content_ui.installed_dir = None;
                }
            }
        });
}

fn server_combo(app: &mut McApp, ui: &mut Ui, plugins: bool) {
    let cur = app.content_ui.server.clone().unwrap_or_else(|| "No server".into());
    egui::ComboBox::from_id_salt("content_server")
        .selected_text(format!("🖥 {cur}"))
        .width(220.0)
        .show_ui(ui, |ui| {
            for s in &app.servers {
                let sel = Some(&s.name) == app.content_ui.server.as_ref();
                let ok = !plugins || server_supports_plugins(s.kind);
                let text = format!("{} ({} {})", s.name, s.kind.label(), s.mc_version);
                if ui.add_enabled(ok, egui::SelectableLabel::new(sel, text)).clicked() {
                    app.content_ui.server = Some(s.name.clone());
                    app.content_ui.installed_dir = None;
                }
            }
        });
}

fn shader_hint(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let Some(inst) = app
        .instances
        .iter()
        .find(|i| Some(&i.name) == app.content_ui.instance.as_ref())
        .cloned()
    else {
        return;
    };
    let status = app.shader_status_text(&inst.name);
    ui.horizontal_wrapped(|ui| {
        ui.label(widgets::dim(format!("Shaders: {status}"), &pal));
        let has_engine = app.shader_status.get(&inst.name).is_some_and(|s| s.engine.is_some());
        if !has_engine {
            if inst.loader == LoaderKind::Vanilla {
                ui.label(RichText::new(
                    "Shader packs need Iris/Oculus (make a Fabric, Quilt, NeoForge or Forge instance) or OptiFine (Loaders tab).",
                ).color(pal.warn));
            } else if ui
                .button("✨ Install shader support")
                .on_hover_text("Adds Iris + Sodium (or Oculus + Embeddium) from Modrinth")
                .clicked()
            {
                app.enable_shaders(&inst.name);
            }
        }
    });
}

fn cf_by_id(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    ui.horizontal(|ui| {
        ui.label(widgets::dim("CurseForge project ID:", &pal));
        ui.add(egui::TextEdit::singleline(&mut app.content_ui.cf_project).desired_width(110.0).hint_text("e.g. 238222"));
        let id = app.content_ui.cf_project.trim().to_string();
        let valid = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit());
        let project = ProjectRef { source: Source::CurseForge, id, title: String::new() };
        if ui.add_enabled(valid, egui::Button::new("⬇ Install")).clicked() {
            app.content_install(project.clone(), None);
        }
        if ui.add_enabled(valid, egui::Button::new("Versions…")).clicked() {
            app.content_open_versions(project);
        }
        if app.config.curseforge_key().is_none() {
            ui.label(widgets::dim("(search needs an API key in Settings › Network; the ID works without)", &pal));
        }
    });
}

fn results(app: &mut McApp, ui: &mut Ui, target: &Target) {
    let pal = app.pal;
    if let Some(e) = &app.content_ui.error {
        ui.label(RichText::new(e).color(pal.danger));
    }
    if app.content_ui.results.is_empty() {
        if !app.content_ui.searching && app.content_ui.error.is_none() {
            ui.label(widgets::dim("Search to see results.", &pal));
        }
        return;
    }
    let mut install = None;
    let mut versions = None;
    let mut details = None;
    let blocked = target.blocked.is_some();
    egui::ScrollArea::vertical().id_salt("content_results").auto_shrink([false, false]).show(ui, |ui| {
        for hit in &app.content_ui.results {
            widgets::card(ui, &pal, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_max_width(ui.available_width() - 230.0);
                        ui.horizontal(|ui| {
                            if crate::views::mods::title_link(ui, &hit.project.title).clicked() {
                                details = Some((hit.project.clone(), hit.page.clone()));
                            }
                            if !hit.author.is_empty() {
                                ui.label(widgets::dim(format!("by {}", hit.author), &pal));
                            }
                        });
                        ui.add(egui::Label::new(widgets::dim(&hit.description, &pal)).truncate());
                        ui.label(widgets::dim(format!("⬇ {}", compact(hit.downloads)), &pal));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let id = format!("{:?}:{}", hit.project.source, hit.project.id);
                        if let Some(job) = app.content_ui.installing.get(&id).copied() {
                            app.job_bar(ui, job, 210.0);
                        } else if ui
                            .add_enabled(!blocked, egui::Button::new(if app.content_ui.kind == ContentKind::Modpack { "⬇ Install pack" } else { "⬇ Install" }))
                            .clicked()
                        {
                            install = Some(hit.project.clone());
                        }
                        if ui.button("Versions…").clicked() {
                            versions = Some(hit.project.clone());
                        }
                        if ui.small_button("🌐").on_hover_text(&hit.page).clicked() {
                            let _ = open::that_detached(&hit.page);
                        }
                    });
                });
            });
            ui.add_space(4.0);
        }
    });
    if let Some(p) = install {
        app.content_install(p, None);
    }
    if let Some(p) = versions {
        app.content_open_versions(p);
    }
    if let Some((p, page)) = details {
        let kind = app.content_ui.kind;
        app.open_details(p, page, crate::views::details::Origin::Content(kind));
    }
}

fn compact(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn installed_panel(app: &mut McApp, ui: &mut Ui, target: &Target) {
    let pal = app.pal;
    let Some(dir) = target.dir.clone() else { return };
    if app.content_ui.installed_dir.as_ref() != Some(&dir) {
        app.content_ui.installed = content::list_installed(app.content_ui.kind, &dir);
        app.content_ui.installed_dir = Some(dir.clone());
    }
    widgets::card(ui, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Installed ({})", app.content_ui.installed.len())).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("📂").on_hover_text("Open the folder").clicked() {
                    open_path(app, &dir);
                }
                if ui.small_button("⟳").on_hover_text("Refresh").clicked() {
                    app.content_ui.installed_dir = None;
                }
            });
        });
        if app.content_ui.kind == ContentKind::ResourcePack && !app.content_ui.mods {
            if let Some(inst) = app.content_ui.instance.clone() {
                if ui
                    .button("↕ Turn on & order…")
                    .on_hover_text("Choose which packs are on and their order (saved to options.txt)")
                    .clicked()
                {
                    app.open_game_options(&inst, crate::views::gameoptions::Tab::Packs);
                }
            }
        }
        if app.content_ui.installed.is_empty() {
            ui.label(widgets::dim("Nothing here yet.", &pal));
            return;
        }
        let mut remove = None;
        egui::ScrollArea::vertical().id_salt("content_installed").max_height(ui.available_height() - 10.0).show(ui, |ui| {
            for item in &app.content_ui.installed {
                ui.horizontal(|ui| {
                    let icon = if item.is_dir { "📁" } else { "📄" };
                    ui.add(egui::Label::new(format!("{icon} {}", item.name)).truncate())
                        .on_hover_text(&item.name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !item.is_dir && ui.small_button("🗑").on_hover_text("Move to the recycle bin").clicked() {
                            remove = Some(dir.join(&item.name));
                        }
                        if !item.is_dir {
                            ui.label(widgets::dim(human_bytes(item.size), &pal));
                        }
                    });
                });
            }
        });
        if let Some(p) = remove {
            app.content_ui.confirm_remove = Some(p);
        }
    });
}

fn versions_dialog(app: &mut McApp, ctx: &egui::Context, target: &Target) {
    let Some(d) = app.content_ui.versions.as_mut() else { return };
    let pal = app.pal;
    let mut open = true;
    let mut install: Option<ContentVersion> = None;
    let filter = target.filter.clone();
    let title = if d.project.title.is_empty() { format!("Project {}", d.project.id) } else { d.project.title.clone() };
    egui::Window::new(format!("{title} — versions"))
        .collapsible(false)
        .default_size([760.0, 520.0])
        .min_width(620.0)
        .open(&mut open)
        .show(ctx, |ui| {
            if let Some(e) = &d.error {
                ui.label(RichText::new(e).color(pal.danger));
                return;
            }
            let Some(list) = &d.list else {
                ui.spinner();
                return;
            };
            if d.kind != ContentKind::Modpack {
                ui.checkbox(&mut d.show_all, "Show versions for other Minecraft versions too");
            }
            let shown: Vec<&ContentVersion> = list
                .iter()
                .filter(|v| {
                    d.show_all
                        || d.kind == ContentKind::Modpack
                        || v.fits(&filter)
                })
                .collect();
            if shown.is_empty() {
                ui.label(widgets::dim("No version fits this target. Tick the box above to see all.", &pal));
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                // one full-width row per version: name/file | type | versions | install
                let w = ui.available_width();
                let name_w = (w - 120.0 - 220.0 - 110.0).max(180.0);
                for (i, v) in shown.into_iter().take(300).enumerate() {
                    let row = egui::Frame::new()
                        .fill(if i % 2 == 0 { pal.panel_hi } else { egui::Color32::TRANSPARENT })
                        .corner_radius(egui::CornerRadius::same(6))
                        .inner_margin(egui::Margin::symmetric(8, 6));
                    row.show(ui, |ui| {
                        ui.set_width(w - 16.0);
                        ui.horizontal(|ui| {
                            ui.allocate_ui_with_layout(egui::vec2(name_w, 36.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(name_w);
                                ui.add(egui::Label::new(RichText::new(&v.file.version).strong()).truncate())
                                    .on_hover_text(&v.file.version);
                                ui.add(egui::Label::new(widgets::dim(&v.file.file_name, &pal)).truncate())
                                    .on_hover_text(&v.file.file_name);
                            });
                            ui.allocate_ui_with_layout(egui::vec2(70.0, 36.0), Layout::left_to_right(Align::Center), |ui| {
                                ui.set_width(70.0);
                                ui.label(if v.release { RichText::new("release").color(pal.accent) } else { RichText::new("beta").color(pal.warn) });
                            });
                            let mut gv = v.game_versions.clone();
                            gv.truncate(5);
                            let more = v.game_versions.len().saturating_sub(5);
                            let mcs = format!("{}{}", gv.join(", "), if more > 0 { format!(" +{more}") } else { String::new() });
                            ui.allocate_ui_with_layout(egui::vec2(220.0, 36.0), Layout::top_down(Align::Min), |ui| {
                                ui.set_width(220.0);
                                ui.add(egui::Label::new(widgets::dim(&mcs, &pal)).truncate())
                                    .on_hover_text(v.game_versions.join(", "));
                                if !v.loaders.is_empty() {
                                    ui.add(egui::Label::new(widgets::dim(v.loaders.join(", "), &pal)).truncate());
                                }
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.add_enabled(target.blocked.is_none(), egui::Button::new("⬇ Install")).clicked() {
                                    install = Some(v.clone());
                                }
                            });
                        });
                    });
                }
            });
        });
    if let Some(v) = install {
        let project = v.file.project.clone();
        app.content_ui.versions = None;
        app.content_install(project, Some(v));
    } else if !open {
        app.content_ui.versions = None;
    }
}

fn remove_dialog(app: &mut McApp, ctx: &egui::Context) {
    let Some(path) = app.content_ui.confirm_remove.clone() else { return };
    let pal = app.pal;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut decision = None;
    egui::Window::new("Remove?")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label(format!("Move {name} to the recycle bin?"));
            ui.horizontal(|ui| {
                if ui.button(RichText::new("Remove").color(pal.danger)).clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
    if let Some(yes) = decision {
        app.content_ui.confirm_remove = None;
        if yes {
            let res = app.services().safe.trash_file(&path);
            match res {
                Ok(()) => app.toast(ToastKind::Success, format!("{name} moved to the recycle bin")),
                Err(e) => app.toast(ToastKind::Error, format!("Could not remove {name}: {e}")),
            }
            app.content_ui.installed_dir = None;
        }
    }
}
