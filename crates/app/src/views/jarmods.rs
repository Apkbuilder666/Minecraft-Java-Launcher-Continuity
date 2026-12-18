//! Jar mods (experimental): the "Jar mods" section on the Mods screen of
//! ModLoader instances. Old mods that replace Minecraft's own classes
//! (ModLoaderMP, PlayerAPI, GuiAPI, AudioMod, the Aether, …) are listed in
//! order, turned on and off, and merged into the instance's own game jar,
//! rebuilt when the list changes and checked again before each launch (see
//! `mclaunch_loaders::jarmods`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText, Ui};
use mclaunch_loaders::jarmods::{self, Report};

use crate::app::{McApp, ToastKind};
use crate::widgets;

/// The game jar's state, as shown under the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum BuildState {
    #[default]
    Unknown,
    Building,
    /// Built (or still up to date): the version launched.
    Built { version_id: String, rebuilt: bool },
    /// No jar mod is on: the plain ModLoader version is launched.
    NothingOn,
    /// The ModLoader version isn't installed yet: built at the first launch.
    WaitingForInstall,
    Failed(String),
}

#[derive(Default)]
pub struct JarModsUi {
    /// The instance `report` is for.
    pub instance: Option<String>,
    pub report: Option<Report>,
    pub loading: bool,
    /// Files in `mods/` that are jar mods (offered "Move to Jar mods").
    pub in_mods: Vec<String>,
    pub build: BuildState,
    pub confirm_remove: Option<String>,
    /// Where the section is on screen (files dropped on it go to jar mods).
    pub rect: Option<egui::Rect>,
    /// What the last automatic setup did (shown until dismissed).
    pub last_setup: Option<mclaunch_loaders::mlsetup::Report>,
    pub setting_up: bool,
    /// Fingerprint of `jarmods/` and `mods/`, and when it was read.
    watch: Option<(u64, Instant)>,
}

fn fingerprint(instance_dir: &std::path::Path) -> u64 {
    let a = crate::views::mods::folder_fingerprint(&jarmods::dir(instance_dir));
    let b = crate::views::mods::folder_fingerprint(&instance_dir.join("mods"));
    a.rotate_left(1) ^ b
}

impl McApp {
    fn jarmods_instance_dir(&self, instance: &str) -> PathBuf {
        self.services().paths.instance_dir(instance)
    }

    /// Re-read the list, its checks and which files in `mods/` are jar
    /// mods (in the background).
    pub(crate) fn refresh_jarmods(&mut self, instance: &str) {
        let Some(inst) = self.instances.iter().find(|i| i.name == instance).cloned() else { return };
        let dir = self.jarmods_instance_dir(instance);
        self.mods_ui.jarmods.loading = true;
        let b = self.backend.clone();
        let name = instance.to_string();
        self.backend.spawn(async move {
            let res = tokio::task::spawn_blocking(move || {
                let report = jarmods::check(&dir, &inst.mc_version);
                let in_mods: Vec<String> = mclaunch_loaders::mldeps::mod_files(&dir.join("mods"))
                    .into_iter()
                    .filter_map(|p| {
                        let bytes = std::fs::read(&p).ok()?;
                        let c = mclaunch_loaders::mldeps::read_archive(&bytes)?;
                        let name = p.file_name()?.to_string_lossy().into_owned();
                        c.jar_mod.then_some(name)
                    })
                    .collect();
                (report, in_mods)
            })
            .await;
            b.apply(move |app| {
                let st = &mut app.mods_ui.jarmods;
                st.loading = false;
                if let Ok((report, in_mods)) = res {
                    st.report = Some(report);
                    st.in_mods = in_mods;
                    st.instance = Some(name);
                }
            });
        });
    }

    /// Build the instance's game jar now, if its ModLoader version is
    /// installed (otherwise it is built at launch).
    pub(crate) fn build_jarmods(&mut self, instance: &str) {
        let Some(inst) = self.instances.iter().find(|i| i.name == instance).cloned() else { return };
        let paths = self.services().paths.clone();
        let safe = self.services().safe.clone();
        if !paths.version_jar(&inst.version_id).is_file() {
            self.mods_ui.jarmods.build = BuildState::WaitingForInstall;
            return;
        }
        self.mods_ui.jarmods.build = BuildState::Building;
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let res = tokio::task::spawn_blocking(move || jarmods::build(&paths, &safe, &inst.name, &inst.version_id))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            b.apply(move |app| {
                app.mods_ui.jarmods.build = match res {
                    Ok(Some(built)) => BuildState::Built { version_id: built.version_id, rebuilt: built.rebuilt },
                    Ok(None) => BuildState::NothingOn,
                    Err(e) => BuildState::Failed(e),
                };
            });
        });
    }

    /// The list changed: read it again and rebuild the jar.
    pub(crate) fn jarmods_changed(&mut self, instance: &str) {
        self.refresh_jarmods(instance);
        self.build_jarmods(instance);
        self.mods_ui.jarmods.watch = None;
    }

    /// Watch `jarmods/` and `mods/` (about once a second) for files added
    /// or removed outside the launcher.
    fn watch_jarmods(&mut self, ctx: &egui::Context, instance: &str) {
        ctx.request_repaint_after(Duration::from_millis(1000));
        let now = Instant::now();
        let st = &self.mods_ui.jarmods;
        let fresh = st.instance.as_deref() == Some(instance);
        if fresh && st.watch.is_some_and(|(_, t)| now.duration_since(t).as_millis() < 900) {
            return;
        }
        let sig = fingerprint(&self.jarmods_instance_dir(instance));
        let changed = st.watch.is_some_and(|(old, _)| old != sig);
        self.mods_ui.jarmods.watch = Some((sig, now));
        if !fresh || changed {
            self.refresh_jarmods(instance);
            self.build_jarmods(instance);
        }
    }

    /// Files dropped while the pointer is over the Jar mods section of a
    /// ModLoader instance go to its jar mods: the instance's name.
    pub(crate) fn jarmods_drop_target(&self, ctx: &egui::Context, dropped: &[PathBuf]) -> Option<String> {
        if self.screen != crate::app::Screen::Mods || dropped.is_empty() {
            return None;
        }
        let Some(crate::views::mods::ModsTarget::Instance(n)) = &self.mods_ui.target else { return None };
        let modloader = self
            .instances
            .iter()
            .any(|i| &i.name == n && i.loader == mclaunch_core::LoaderKind::ModLoader);
        let archives = dropped
            .iter()
            .all(|p| p.file_name().is_some_and(|f| jarmods::is_archive_name(&f.to_string_lossy())));
        let rect = self.mods_ui.jarmods.rect?;
        let pos = ctx.input(|i| i.pointer.hover_pos().or(i.pointer.latest_pos()))?;
        (modloader && archives && rect.contains(pos)).then(|| n.clone())
    }

    /// Set up ModLoader mods automatically: each file goes where it works
    /// (`mods/`, Jar mods in order, `resources/`, its config into the game
    /// folder). `files: None` sorts what is already in `mods/`.
    pub fn setup_modloader_files(&mut self, instance: &str, files: Vec<PathBuf>) {
        self.run_modloader_setup(instance, Some(files));
    }

    fn run_modloader_setup(&mut self, instance: &str, files: Option<Vec<PathBuf>>) {
        let svc = self.services().clone();
        let dir = svc.paths.instance_dir(instance);
        let name = instance.to_string();
        self.mods_ui.jarmods.setting_up = true;
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let report = tokio::task::spawn_blocking(move || match files {
                Some(f) => mclaunch_loaders::mlsetup::setup(&svc.safe, &dir, &f),
                None => mclaunch_loaders::mlsetup::tidy(&svc.safe, &dir),
            })
            .await
            .unwrap_or_default();
            b.apply(move |app| {
                app.mods_ui.jarmods.setting_up = false;
                let (ok, bad) = (report.done.len(), report.errors.len());
                let msg = match (ok, bad) {
                    (0, 0) => "Nothing to set up: everything is where it works".to_string(),
                    (n, 0) => format!("Set up {n} file(s)"),
                    (n, e) => format!("Set up {n} file(s); {e} couldn't be"),
                };
                app.toast(if bad > 0 { ToastKind::Error } else { ToastKind::Success }, msg);
                app.mods_ui.jarmods.last_setup = Some(report);
                app.refresh_mods();
                app.jarmods_changed(&name);
            });
        });
    }

    pub fn import_jar_mods(&mut self, instance: &str, files: Vec<PathBuf>) {
        let svc = self.services().clone();
        for (name, res) in jarmods::import(&svc.safe, &svc.paths.instance_dir(instance), &files) {
            match res {
                Ok(n) => self.toast(ToastKind::Success, format!("Added {n} to the jar mods")),
                Err(e) => self.toast(ToastKind::Error, format!("{name}: {e}")),
            }
        }
        self.jarmods_changed(instance);
    }

    pub(crate) fn pick_jar_mods(&mut self, instance: &str) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Add jar mods")
            .add_filter("Jar mod (zip or jar)", &["zip", "jar"])
            .pick_files();
        let b = self.backend.clone();
        let n = instance.to_string();
        self.backend.spawn(async move {
            if let Some(files) = dialog.await {
                let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
                b.apply(move |app| app.import_jar_mods(&n, paths));
            }
        });
    }

    pub(crate) fn move_to_jarmods(&mut self, instance: &str, file: &str) {
        let svc = self.services().clone();
        match jarmods::move_from_mods(&svc.safe, &svc.paths.instance_dir(instance), file) {
            Ok(n) => self.toast(ToastKind::Success, format!("Moved {n} to the jar mods")),
            Err(e) => self.toast(ToastKind::Error, format!("{file}: {e}")),
        }
        self.refresh_mods();
        self.jarmods_changed(instance);
    }

    fn jarmods_reorder(&mut self, instance: &str, from: usize, to: usize) {
        let Some(report) = &self.mods_ui.jarmods.report else { return };
        let mut names: Vec<String> = report.mods.iter().map(|m| m.name.clone()).collect();
        if from >= names.len() || to >= names.len() || from == to {
            return;
        }
        let n = names.remove(from);
        names.insert(to, n);
        let svc = self.services().clone();
        if let Err(e) = jarmods::save_order(&svc.safe, &svc.paths.instance_dir(instance), &names) {
            self.toast(ToastKind::Error, e.to_string());
        }
        self.jarmods_changed(instance);
    }

    fn jarmods_toggle(&mut self, instance: &str, file: &str, on: bool) {
        let svc = self.services().clone();
        if let Err(e) = jarmods::set_enabled(&svc.safe, &svc.paths.instance_dir(instance), file, on) {
            self.toast(ToastKind::Error, e.to_string());
        }
        self.jarmods_changed(instance);
    }

    fn jarmods_remove(&mut self, instance: &str, file: &str) {
        let svc = self.services().clone();
        match jarmods::remove(&svc.safe, &svc.paths.instance_dir(instance), file) {
            Ok(()) => self.toast(ToastKind::Success, format!("Moved {file} to the recycle bin")),
            Err(e) => self.toast(ToastKind::Error, e.to_string()),
        }
        self.jarmods_changed(instance);
    }
}

enum Act {
    Add,
    Folder,
    Sort,
    DismissSetup,
    Move(usize, usize),
    Toggle(String, bool),
    AskRemove(String),
    Remove(String),
    CancelRemove,
    MoveFromMods(String),
}

/// The section. `instance` is a ModLoader instance.
pub fn section(app: &mut McApp, ui: &mut Ui, instance: &str) {
    app.watch_jarmods(ui.ctx(), instance);
    let pal = app.pal;
    let running = app.game.as_ref().is_some_and(|g| g.instance == instance);
    let mut acts = Vec::new();
    let st = &app.mods_ui.jarmods;
    let report = st.report.as_ref().filter(|_| st.instance.as_deref() == Some(instance));
    let hovering_files = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
    let top_left = ui.cursor().min;
    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("Jar mods").strong());
            widgets::badge(ui, "EXPERIMENTAL", pal.warn).on_hover_text(
                "New: merging old mods into the game jar works for the mods it was tested with, but not every jar mod was made to be combined. Keep backups of your worlds.",
            );
            if st.loading {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("📂 Open folder").clicked() {
                    acts.push(Act::Folder);
                }
                if st.setting_up {
                    ui.spinner();
                } else if ui
                    .button("⚙ Sort automatically")
                    .on_hover_text("Moves jar mods found in mods/ here (libraries first), and re-packs mods whose classes sit in a folder inside their zip")
                    .clicked()
                {
                    acts.push(Act::Sort);
                }
                if ui
                    .button("+ Add jar mods…")
                    .on_hover_text("Zips or jars that replace Minecraft's own classes (ModLoaderMP, PlayerAPI, GuiAPI, AudioMod, the Aether, …)")
                    .clicked()
                {
                    acts.push(Act::Add);
                }
            });
        });
        ui.label(widgets::dim(
            "Merged into this instance's game jar before launch, top to bottom: when two change the same file, the lower one wins. Drop zips or jars here to add them.",
            &pal,
        ));
        if hovering_files {
            ui.label(RichText::new("⬇ Drop here to add as jar mods").color(pal.accent).strong());
        }
        // What the last automatic setup did with each file.
        if let Some(r) = &st.last_setup {
            egui::Frame::new()
                .fill(pal.panel_hi)
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("✔ Set up automatically").color(pal.accent).strong());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("OK").clicked() {
                                acts.push(Act::DismissSetup);
                            }
                        });
                    });
                    for (_, placed) in &r.done {
                        for p in placed {
                            ui.label(widgets::dim(format!("• {}", p.describe()), &pal));
                        }
                    }
                    for (f, e) in &r.errors {
                        ui.label(RichText::new(format!("✖ {f}: {e}")).color(pal.danger));
                    }
                });
            ui.add_space(4.0);
        }
        // Jar mods sitting in mods/, where ModLoader can't load them.
        for f in &st.in_mods {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("⚠").color(pal.warn));
                ui.label(RichText::new(format!("{f} in mods/ is a jar mod: it only works merged into the game jar.")).color(pal.warn));
                if ui.small_button("➡ Move to Jar mods").clicked() {
                    acts.push(Act::MoveFromMods(f.clone()));
                }
            });
        }
        let Some(report) = report else {
            return;
        };
        ui.add_space(4.0);
        if report.mods.is_empty() {
            ui.label(widgets::dim("No jar mods yet.", &pal));
        }
        let n = report.mods.len();
        for (i, m) in report.mods.iter().enumerate() {
            let id = egui::Id::new(("jarmod_row", &m.name));
            let row = ui.dnd_drag_source(id, i, |ui| {
                egui::Frame::new()
                    .fill(pal.panel_hi)
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(widgets::dim(format!("☰ {}", i + 1), &pal));
                            let name = RichText::new(&m.name).strong();
                            let name = if m.enabled { name } else { name.color(pal.dim).strikethrough() };
                            ui.add(egui::Label::new(name).truncate()).on_hover_text(&m.file);
                            ui.label(widgets::dim(mclaunch_core::human_bytes(m.size), &pal));
                            if i + 1 == n && n > 1 {
                                widgets::badge(ui, "wins conflicts", pal.dim);
                            }
                        });
                    });
            });
            let r = row.response;
            if let Some(from) = r.dnd_release_payload::<usize>() {
                acts.push(Act::Move(*from, i));
            }
            if r.dnd_hover_payload::<usize>().is_some() {
                ui.painter().hline(r.rect.x_range(), r.rect.top(), egui::Stroke::new(2.0_f32, pal.accent));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut on = m.enabled;
                if widgets::toggle(ui, &pal, &mut on).on_hover_text(if m.enabled { "Turn off" } else { "Turn on" }).changed() {
                    acts.push(Act::Toggle(m.file.clone(), on));
                }
                if ui.add_enabled(i > 0, egui::Button::new("⬆").small()).on_hover_text("Merge earlier").clicked() {
                    acts.push(Act::Move(i, i - 1));
                }
                if ui.add_enabled(i + 1 < n, egui::Button::new("⬇").small()).on_hover_text("Merge later (wins)").clicked() {
                    acts.push(Act::Move(i, i + 1));
                }
                if ui.small_button("🗑").on_hover_text("Remove (recycle bin)").clicked() {
                    acts.push(Act::AskRemove(m.file.clone()));
                }
                for (_, w) in report.warnings.iter().filter(|(f, _)| *f == m.name) {
                    ui.label(RichText::new(format!("⚠ {w}")).color(pal.warn));
                }
            });
            ui.add_space(2.0);
        }
        for c in &report.conflicts {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("⚠").color(pal.warn));
                let classes = if c.classes == 1 { "1 class".to_string() } else { format!("{} classes", c.classes) };
                ui.label(
                    RichText::new(format!(
                        "{} and {} both replace {classes} (e.g. {}): {} wins, it is lower in the list.",
                        c.first, c.winner, c.example, c.winner
                    ))
                    .color(pal.warn),
                );
            });
        }
        if !report.mods.is_empty() {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| match &st.build {
                BuildState::Building => {
                    ui.spinner();
                    ui.label(widgets::dim("Building the game jar…", &pal));
                }
                BuildState::Built { version_id, rebuilt } => {
                    ui.label(RichText::new("✔").color(pal.accent));
                    let what = if *rebuilt { "Game jar built" } else { "Game jar up to date" };
                    ui.label(widgets::dim(format!("{what}: {version_id}"), &pal));
                }
                BuildState::NothingOn => {
                    ui.label(widgets::dim("All jar mods are off: the game starts with ModLoader only.", &pal));
                }
                BuildState::WaitingForInstall => {
                    ui.label(widgets::dim("The game jar is built at the first launch (Minecraft isn't installed yet).", &pal));
                }
                BuildState::Failed(e) => {
                    ui.label(RichText::new(format!("✖ The game jar can't be built: {e}. The game won't start until this is fixed.")).color(pal.danger));
                }
                BuildState::Unknown => {}
            });
        }
        if running {
            ui.label(widgets::dim("Changes apply the next time the game starts.", &pal));
        }
    });
    // the card's area, for files dropped on it
    app.mods_ui.jarmods.rect = Some(egui::Rect::from_min_max(top_left, egui::pos2(ui.max_rect().right(), ui.cursor().top())));
    ui.add_space(6.0);

    if let Some(file) = app.mods_ui.jarmods.confirm_remove.clone() {
        egui::Window::new("Remove jar mod")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                ui.label(format!("Remove {file}?"));
                ui.label(widgets::dim("The file goes to the recycle bin, so you can restore it.", &pal));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("🗑 Remove").color(pal.danger)).clicked() {
                        acts.push(Act::Remove(file.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        acts.push(Act::CancelRemove);
                    }
                });
            });
    }

    for a in acts {
        match a {
            Act::Add => app.pick_jar_mods(instance),
            Act::Sort => app.run_modloader_setup(instance, None),
            Act::DismissSetup => app.mods_ui.jarmods.last_setup = None,
            Act::Folder => {
                let dir = jarmods::dir(&app.services().paths.instance_dir(instance));
                let _ = app.services().safe.create_dir_all(&dir);
                crate::views::settings::open_path(app, &dir);
            }
            Act::Move(from, to) => app.jarmods_reorder(instance, from, to),
            Act::Toggle(f, on) => app.jarmods_toggle(instance, &f, on),
            Act::AskRemove(f) => app.mods_ui.jarmods.confirm_remove = Some(f),
            Act::Remove(f) => {
                app.mods_ui.jarmods.confirm_remove = None;
                app.jarmods_remove(instance, &f);
            }
            Act::CancelRemove => app.mods_ui.jarmods.confirm_remove = None,
            Act::MoveFromMods(f) => app.move_to_jarmods(instance, &f),
        }
    }
}
