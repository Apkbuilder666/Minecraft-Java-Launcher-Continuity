//! Worlds: every world of an instance with its size and last played time,
//! backups (manual and automatic before each launch), restore, copy to
//! another instance, import and export.

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText, Sense, Ui};

use crate::app::{McApp, ToastKind};
use crate::backend::{JobDone, JobId};
use crate::views::settings::open_path;
use crate::widgets;
use crate::worlds::{self, human_size, Backup, World};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldsTab {
    Worlds,
    Screenshots,
}

impl Default for WorldsTab {
    fn default() -> Self {
        // developer aid (screenshots): open the Screenshots tab at startup
        match std::env::var("MCLAUNCH_WORLDS_TAB").as_deref() {
            Ok("screenshots") => WorldsTab::Screenshots,
            _ => WorldsTab::Worlds,
        }
    }
}

#[derive(Default)]
pub struct WorldsUi {
    pub instance: Option<String>,
    pub tab: WorldsTab,
    pub shots: crate::views::screenshots::ShotsUi,
    worlds: Vec<World>,
    loaded_for: Option<String>,
    loading: bool,
    selected: Option<String>,
    /// Backups of the selected world.
    backups: Vec<Backup>,
    backups_for: Option<(String, String)>,
    /// Total size of every backup of the instance.
    backups_total: u64,
    confirm: Option<Confirm>,
    icons: HashMap<PathBuf, Option<egui::TextureHandle>>,
    /// World folder -> running job.
    busy: HashMap<String, JobId>,
}

enum Confirm {
    Delete(String, String),
    Restore { folder: String, backup: PathBuf, when: String },
    DeleteBackup(PathBuf, String),
}

enum Action {
    Instance(String),
    Select(String),
    Backup(String),
    Restore(String, PathBuf, bool),
    DeleteBackup(PathBuf),
    CopyTo(String, String),
    Export(String),
    ImportZip,
    ImportFolder,
    OpenSaves,
    OpenWorld(String),
    OpenBackups(String),
    Delete(String),
    Ask(Confirm),
    CloseConfirm,
    SaveConfig,
}

impl McApp {
    /// Show the Worlds screen for an instance.
    pub fn open_worlds(&mut self, instance: &str) {
        self.worlds_ui.instance = Some(instance.to_string());
        self.worlds_ui.loaded_for = None;
        self.screen = crate::app::Screen::Worlds;
    }

    pub fn refresh_worlds(&mut self) {
        let Some(name) = self.worlds_ui.instance.clone() else { return };
        self.worlds_ui.loading = true;
        let paths = self.services().paths.clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let n = name.clone();
            let res = tokio::task::spawn_blocking(move || {
                let list = worlds::list_worlds(&paths.instance_dir(&n));
                let total = worlds::dir_size(&paths.backups_dir().join("worlds").join(&n));
                (list, total)
            })
            .await;
            b.apply(move |app| {
                let st = &mut app.worlds_ui;
                if st.instance.as_deref() != Some(&name) {
                    return;
                }
                st.loading = false;
                if let Ok((list, total)) = res {
                    if st.selected.as_ref().is_none_or(|s| !list.iter().any(|w| &w.folder == s)) {
                        st.selected = list.first().map(|w| w.folder.clone());
                    }
                    st.worlds = list;
                    st.backups_total = total;
                    st.loaded_for = Some(name);
                    st.backups_for = None;
                }
            });
        });
    }

    fn refresh_backups(&mut self) {
        let (Some(inst), Some(w)) = (self.worlds_ui.instance.clone(), self.worlds_ui.selected.clone()) else {
            self.worlds_ui.backups.clear();
            return;
        };
        self.worlds_ui.backups = worlds::list_backups(&self.services().paths, &inst, &w);
        self.worlds_ui.backups_for = Some((inst, w));
    }

    /// Run a world job; refreshes the list when it ends.
    fn world_job(
        &mut self,
        folder: &str,
        label: String,
        f: impl FnOnce(mclaunch_core::LauncherPaths, mclaunch_safety::SafePath) -> Result<String, String> + Send + 'static,
    ) {
        let key = folder.to_string();
        let job = self.backend.job(label, move |j| async move {
            let (paths, safe) = (j.services.paths.clone(), j.services.safe.clone());
            let res = tokio::task::spawn_blocking(move || f(paths, safe)).await?;
            j.backend.apply(move |app| {
                app.worlds_ui.busy.remove(&key);
                app.refresh_worlds();
            });
            Ok(JobDone::msg(res.map_err(anyhow::Error::msg)?))
        });
        self.worlds_ui.busy.insert(folder.to_string(), job);
    }

    fn import_worlds(&mut self, items: Vec<PathBuf>) {
        let Some(inst) = self.worlds_ui.instance.clone() else { return };
        self.world_job("", format!("Importing world into {inst}"), move |paths, safe| {
            let saves = paths.instance_dir(&inst).join("saves");
            let mut done = Vec::new();
            for p in items {
                let base = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let folder = worlds::free_folder(&saves, &base);
                if p.is_dir() {
                    if !worlds::is_world(&p) {
                        return Err(format!("{} is not a world folder (no level.dat)", p.display()));
                    }
                    worlds::copy_world(&safe, &p, &saves.join(&folder))?;
                } else {
                    worlds::extract_world(&safe, &p, &saves.join(&folder))?;
                }
                done.push(folder);
            }
            Ok(format!("Imported {} into {inst}", done.join(", ")))
        });
    }
}

pub fn show(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut actions = Vec::new();

    // Instance: the chosen one, else the selected one, else the first.
    let valid = app.worlds_ui.instance.as_ref().is_some_and(|n| app.instances.iter().any(|i| &i.name == n));
    if !valid {
        app.worlds_ui.instance = app
            .selected_instance()
            .map(|i| i.name.clone())
            .or_else(|| app.instances.first().map(|i| i.name.clone()));
        app.worlds_ui.loaded_for = None;
    }
    let Some(inst) = app.worlds_ui.instance.clone() else {
        widgets::pixel_heading(ui, "Worlds", 16.0);
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label("No instances yet. Create one on the Instances screen, play, and your worlds show up here.");
        });
        return;
    };
    if app.worlds_ui.loaded_for.as_deref() != Some(&inst) && !app.worlds_ui.loading {
        app.refresh_worlds();
    }
    let sel_key = app.worlds_ui.instance.clone().zip(app.worlds_ui.selected.clone());
    if app.worlds_ui.backups_for != sel_key {
        app.refresh_backups();
    }

    let shots_tab = app.worlds_ui.tab == WorldsTab::Screenshots;
    ui.horizontal(|ui| {
        widgets::pixel_heading(ui, "Worlds", 16.0);
        ui.add_space(12.0);
        ui.selectable_value(&mut app.worlds_ui.tab, WorldsTab::Worlds, "🌍 Worlds");
        ui.selectable_value(&mut app.worlds_ui.tab, WorldsTab::Screenshots, "📸 Screenshots");
        ui.add_space(12.0);
        egui::ComboBox::from_id_salt("worlds_instance")
            .selected_text(&inst)
            .width(260.0)
            .show_ui(ui, |ui| {
                for i in &app.instances {
                    if ui.selectable_label(i.name == inst, &i.name).clicked() {
                        actions.push(Action::Instance(i.name.clone()));
                    }
                }
            });
        if shots_tab {
            return;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("📂 Open saves").clicked() {
                actions.push(Action::OpenSaves);
            }
            ui.menu_button("📥 Import world", |ui| {
                if ui.button("From a zip…").clicked() {
                    actions.push(Action::ImportZip);
                    ui.close_menu();
                }
                if ui.button("From a folder…").clicked() {
                    actions.push(Action::ImportFolder);
                    ui.close_menu();
                }
            });
            if let Some(job) = app.worlds_ui.busy.get("").copied() {
                app.job_bar(ui, job, 200.0);
            }
        });
    });
    ui.add_space(10.0);

    if shots_tab {
        crate::views::screenshots::show(app, ui, &inst);
        finish(app, ui, actions);
        return;
    }

    let st = &app.worlds_ui;
    if st.worlds.is_empty() {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            if st.loading {
                ui.spinner();
            } else {
                ui.label(RichText::new("No worlds yet").strong());
                ui.label(widgets::dim(
                    "Create a world in game, or import one from a zip or folder (worlds downloaded from the internet, or exported from another launcher).",
                    &pal,
                ));
            }
        });
        finish(app, ui, actions);
        return;
    }

    // Two columns: the list, and the selected world.
    let full = ui.available_rect_before_wrap();
    let right_w = 360.0_f32.min(full.width() * 0.45);
    let gap = 14.0;
    let left = egui::Rect::from_min_max(full.min, egui::pos2(full.max.x - right_w - gap, full.max.y));
    let right = egui::Rect::from_min_max(egui::pos2(full.max.x - right_w, full.min.y), full.max);
    let mut lui = ui.new_child(egui::UiBuilder::new().max_rect(left).layout(Layout::top_down(Align::Min)));
    world_list(app, &mut lui, &mut actions);
    let mut rui = ui.new_child(egui::UiBuilder::new().max_rect(right).layout(Layout::top_down(Align::Min)));
    egui::ScrollArea::vertical()
        .id_salt("world_detail")
        .auto_shrink([false, false])
        .show(&mut rui, |ui| detail(app, ui, &inst, &mut actions));
    ui.allocate_rect(full, Sense::hover());
    finish(app, ui, actions);
}

fn icon_for(app: &mut McApp, ctx: &egui::Context, w: &World) -> Option<egui::TextureHandle> {
    let path = w.icon.clone()?;
    app.worlds_ui
        .icons
        .entry(path.clone())
        .or_insert_with(|| {
            let bytes = std::fs::read(&path).ok()?;
            widgets::texture_from_bytes(ctx, &path.to_string_lossy(), &bytes, 64)
        })
        .clone()
}

fn world_icon(ui: &mut Ui, pal: &crate::theme::Palette, tex: Option<&egui::TextureHandle>, size: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(size, size), Sense::hover());
    match tex {
        Some(t) => {
            ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        None => {
            ui.painter().rect_filled(rect, 6.0, pal.panel_hi);
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "🌍", egui::FontId::proportional(size * 0.5), pal.dim);
        }
    }
}

fn world_list(app: &mut McApp, ui: &mut Ui, actions: &mut Vec<Action>) {
    let pal = app.pal;
    let ctx = ui.ctx().clone();
    let worlds = app.worlds_ui.worlds.clone();
    let total: u64 = worlds.iter().map(|w| w.size).sum();
    ui.label(widgets::dim(format!("{} world(s) · {}", worlds.len(), human_size(total)), &pal));
    ui.add_space(4.0);
    egui::ScrollArea::vertical().id_salt("world_list").auto_shrink([false, false]).show(ui, |ui| {
        for w in &worlds {
            let tex = icon_for(app, &ctx, w);
            let selected = app.worlds_ui.selected.as_deref() == Some(w.folder.as_str());
            let busy = app.worlds_ui.busy.get(&w.folder).copied();
            let resp = widgets::clickable_area(ui, egui::vec2(ui.available_width(), 86.0), |ui| {
                egui::Frame::new()
                    .fill(if selected { pal.panel_hi } else { pal.panel })
                    .stroke(egui::Stroke::new(if selected { 1.5_f32 } else { 1.0 }, if selected { pal.accent } else { pal.border }))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            world_icon(ui, &pal, tex.as_ref(), 52.0);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(RichText::new(&w.name).strong().size(15.0)).truncate());
                                    if w.hardcore {
                                        widgets::badge(ui, "Hardcore", pal.danger);
                                    }
                                });
                                let mut parts = Vec::new();
                                if let Some(m) = w.game_mode {
                                    parts.push(m.label().to_string());
                                }
                                if let Some(v) = &w.version {
                                    parts.push(v.clone());
                                }
                                parts.push(human_size(w.size));
                                ui.label(widgets::dim(parts.join(" · "), &pal));
                                ui.label(widgets::dim(
                                    match w.last_played {
                                        Some(t) => format!("Played {}", widgets::ago(t)),
                                        None => "Never played".into(),
                                    },
                                    &pal,
                                ));
                            });
                            if let Some(job) = busy {
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    app.job_bar(ui, job, 140.0);
                                });
                            }
                        });
                    });
            });
            if resp.clicked() {
                actions.push(Action::Select(w.folder.clone()));
            }
            ui.add_space(6.0);
        }
    });
}

fn detail(app: &mut McApp, ui: &mut Ui, inst: &str, actions: &mut Vec<Action>) {
    let pal = app.pal;
    let Some(w) = app.worlds_ui.selected.clone().and_then(|s| app.worlds_ui.worlds.iter().find(|w| w.folder == s).cloned()) else {
        return;
    };
    let tex = icon_for(app, &ui.ctx().clone(), &w);
    let busy = app.worlds_ui.busy.contains_key(&w.folder);
    let running = app.game.as_ref().is_some_and(|g| g.instance == inst);

    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            world_icon(ui, &pal, tex.as_ref(), 64.0);
            ui.vertical(|ui| {
                ui.add(egui::Label::new(RichText::new(&w.name).strong().size(18.0)).truncate());
                ui.label(widgets::dim(format!("saves/{}", w.folder), &pal));
            });
        });
        ui.add_space(8.0);
        egui::Grid::new("world_info").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
            widgets::info_row(ui, &pal, "Size", human_size(w.size));
            let played = w
                .last_played
                .map(|t| format!("{} ({})", t.with_timezone(&chrono::Local).format("%d %b %Y, %H:%M"), widgets::ago(t)))
                .unwrap_or_else(|| "—".into());
            widgets::info_row(ui, &pal, "Last played", played);
            let mode = w.game_mode.map(|m| m.label()).unwrap_or("—");
            let mode = if w.hardcore { format!("{mode} (hardcore)") } else { mode.to_string() };
            widgets::info_row(ui, &pal, "Game mode", mode);
            widgets::info_row(ui, &pal, "Cheats", if w.cheats { "On" } else { "Off" });
            if let Some(v) = &w.version {
                widgets::info_row(ui, &pal, "Saved with", format!("Minecraft {v}"));
            }
            widgets::info_row(ui, &pal, "Backups", app.worlds_ui.backups.len().to_string());
        });
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, widgets::accent_button_widget(&pal, "💾 Back up now"))
                .on_hover_text("Zip the world into backups/ (also safe while the game runs, but saving in game first is best)")
                .clicked()
            {
                actions.push(Action::Backup(w.folder.clone()));
            }
            ui.add_enabled_ui(!busy, |ui| {
                ui.menu_button("Copy to…", |ui| {
                    let others: Vec<String> = app.instances.iter().map(|i| i.name.clone()).filter(|n| n != inst).collect();
                    if others.is_empty() {
                        ui.label(widgets::dim("No other instance", &pal));
                    }
                    for n in others {
                        if ui.button(&n).clicked() {
                            actions.push(Action::CopyTo(w.folder.clone(), n));
                            ui.close_menu();
                        }
                    }
                });
            });
            if ui.add_enabled(!busy, egui::Button::new("⬆ Export…")).on_hover_text("Save the world as a zip anywhere").clicked() {
                actions.push(Action::Export(w.folder.clone()));
            }
        });
        ui.horizontal(|ui| {
            if ui.button("📂 Open folder").clicked() {
                actions.push(Action::OpenWorld(w.folder.clone()));
            }
            if ui
                .add_enabled(!busy && !running, egui::Button::new(RichText::new("🗑 Delete…").color(pal.danger)))
                .on_disabled_hover_text("Close the game first")
                .clicked()
            {
                actions.push(Action::Ask(Confirm::Delete(w.folder.clone(), w.name.clone())));
            }
        });
    });
    ui.add_space(10.0);

    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            widgets::section(ui, &pal, "Backups", "");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("📂").on_hover_text("Open this world's backup folder").clicked() {
                    actions.push(Action::OpenBackups(w.folder.clone()));
                }
            });
        });
        if app.worlds_ui.backups.is_empty() {
            ui.label(widgets::dim("No backups of this world yet.", &pal));
        }
        egui::Grid::new("world_backups").num_columns(3).striped(true).spacing([10.0, 6.0]).show(ui, |ui| {
            for b in &app.worlds_ui.backups {
                ui.horizontal(|ui| {
                    ui.label(b.created.format("%d %b %Y, %H:%M").to_string());
                    if b.auto {
                        widgets::badge(ui, "auto", pal.dim);
                    }
                });
                ui.label(widgets::dim(human_size(b.size), &pal));
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!busy && !running, |ui| {
                        ui.menu_button("Restore", |ui| {
                            if ui
                                .button("Replace the world")
                                .on_hover_text("The current world goes to the recycle bin first")
                                .clicked()
                            {
                                actions.push(Action::Ask(Confirm::Restore {
                                    folder: w.folder.clone(),
                                    backup: b.path.clone(),
                                    when: b.created.format("%d %b %Y, %H:%M").to_string(),
                                }));
                                ui.close_menu();
                            }
                            if ui.button("As a new world").on_hover_text("Keeps the current world").clicked() {
                                actions.push(Action::Restore(w.folder.clone(), b.path.clone(), true));
                                ui.close_menu();
                            }
                        });
                    });
                    if ui.small_button("🗑").on_hover_text("Delete this backup").clicked() {
                        actions.push(Action::Ask(Confirm::DeleteBackup(b.path.clone(), b.created.format("%d %b %Y, %H:%M").to_string())));
                    }
                });
                ui.end_row();
            }
        });
    });
    ui.add_space(10.0);

    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        widgets::section(ui, &pal, "Automatic backups", "");
        if ui
            .checkbox(&mut app.config.backup_worlds_on_launch, "Back up worlds before each launch")
            .on_hover_text("Only worlds that changed since their last backup are zipped, so it is quick")
            .changed()
        {
            actions.push(Action::SaveConfig);
        }
        ui.add_enabled_ui(app.config.backup_worlds_on_launch, |ui| {
            ui.horizontal(|ui| {
                ui.label("Keep the last");
                if ui.add(egui::DragValue::new(&mut app.config.world_backups_keep).range(1..=50)).changed() {
                    actions.push(Action::SaveConfig);
                }
                ui.label("automatic backups per world");
            });
        });
        ui.label(widgets::dim(
            format!(
                "Backups you make yourself are never deleted. All backups of {inst}: {}.",
                human_size(app.worlds_ui.backups_total)
            ),
            &pal,
        ));
    });
}

fn finish(app: &mut McApp, ui: &mut Ui, mut actions: Vec<Action>) {
    let pal = app.pal;
    if let Some(c) = &app.worlds_ui.confirm {
        let (title, text, ok) = match c {
            Confirm::Delete(_, name) => (
                "Delete world?",
                format!("Move \"{name}\" to the recycle bin? Its backups are kept."),
                "🗑 Delete",
            ),
            Confirm::Restore { when, .. } => (
                "Restore backup?",
                format!("Replace the world with the backup from {when}? The current world goes to the recycle bin, so you can still get it back."),
                "Restore",
            ),
            Confirm::DeleteBackup(_, when) => ("Delete backup?", format!("Delete the backup from {when}? This cannot be undone."), "Delete"),
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                ui.set_max_width(380.0);
                ui.label(text);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button(RichText::new(ok).color(pal.danger)).clicked() {
                        let c = app.worlds_ui.confirm.take().expect("open");
                        actions.push(match c {
                            Confirm::Delete(f, _) => Action::Delete(f),
                            Confirm::Restore { folder, backup, .. } => Action::Restore(folder, backup, false),
                            Confirm::DeleteBackup(p, _) => Action::DeleteBackup(p),
                        });
                    }
                    if ui.button("Cancel").clicked() {
                        actions.push(Action::CloseConfirm);
                    }
                });
            });
    }

    let inst = app.worlds_ui.instance.clone().unwrap_or_default();
    for a in actions {
        match a {
            Action::Instance(n) => {
                app.worlds_ui.instance = Some(n);
                app.worlds_ui.selected = None;
                app.worlds_ui.loaded_for = None;
            }
            Action::Select(f) => app.worlds_ui.selected = Some(f),
            Action::Backup(f) => {
                let (i, f2) = (inst.clone(), f.clone());
                app.world_job(&f, format!("Backing up {f}"), move |paths, safe| {
                    let b = worlds::backup_world(&paths, &safe, &i, &f2, false)?;
                    Ok(format!("Backed up {f2} ({})", human_size(b.size)))
                });
            }
            Action::Restore(f, backup, as_copy) => {
                let (i, f2) = (inst.clone(), f.clone());
                app.world_job(&f, format!("Restoring {f}"), move |paths, safe| {
                    let folder = worlds::restore_backup(&paths, &safe, &i, &f2, &backup, as_copy)?;
                    Ok(if as_copy { format!("Restored as \"{folder}\"") } else { format!("Restored {folder}") })
                });
            }
            Action::DeleteBackup(p) => {
                let safe = app.services().safe.clone();
                match safe.remove_file(&p) {
                    Ok(()) => app.toast(ToastKind::Success, "Backup deleted"),
                    Err(e) => app.toast(ToastKind::Error, e.to_string()),
                }
                app.worlds_ui.backups_for = None;
                app.refresh_worlds();
            }
            Action::CopyTo(f, to) => {
                let (i, f2) = (inst.clone(), f.clone());
                app.world_job(&f, format!("Copying {f} to {to}"), move |paths, safe| {
                    let src = paths.instance_dir(&i).join("saves").join(&f2);
                    let saves = paths.instance_dir(&to).join("saves");
                    let folder = worlds::free_folder(&saves, &f2);
                    worlds::copy_world(&safe, &src, &saves.join(&folder))?;
                    Ok(format!("Copied {f2} to {to} as \"{folder}\""))
                });
            }
            Action::Export(f) => {
                let dir = app.services().paths.instance_dir(&inst).join("saves").join(&f);
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Export world")
                    .set_file_name(format!("{f}.zip"))
                    .add_filter("Zip", &["zip"])
                    .save_file();
                let b = app.backend.clone();
                app.backend.spawn(async move {
                    let Some(file) = dialog.await else { return };
                    let out = file.path().to_path_buf();
                    let (o2, f2) = (out.clone(), f.clone());
                    let res = tokio::task::spawn_blocking(move || {
                        let file = std::fs::File::create(&o2)?;
                        worlds::zip_dir(&dir, &f2, std::io::BufWriter::new(file))
                    })
                    .await;
                    b.apply(move |app| match res {
                        Ok(Ok(_)) => app.toast(ToastKind::Success, format!("Exported {}", out.display())),
                        Ok(Err(e)) => app.toast(ToastKind::Error, format!("Export failed: {e}")),
                        Err(e) => app.toast(ToastKind::Error, format!("Export failed: {e}")),
                    });
                });
            }
            Action::ImportZip | Action::ImportFolder => {
                let zip = matches!(a, Action::ImportZip);
                let b = app.backend.clone();
                app.backend.spawn(async move {
                    let picked: Vec<PathBuf> = if zip {
                        rfd::AsyncFileDialog::new()
                            .set_title("Import worlds")
                            .add_filter("World zip", &["zip"])
                            .pick_files()
                            .await
                            .map(|v| v.iter().map(|f| f.path().to_path_buf()).collect())
                            .unwrap_or_default()
                    } else {
                        rfd::AsyncFileDialog::new()
                            .set_title("Import a world folder")
                            .pick_folder()
                            .await
                            .map(|f| vec![f.path().to_path_buf()])
                            .unwrap_or_default()
                    };
                    if !picked.is_empty() {
                        b.apply(move |app| app.import_worlds(picked));
                    }
                });
            }
            Action::OpenSaves => {
                let dir = app.services().paths.instance_dir(&inst).join("saves");
                open_path(app, &dir);
            }
            Action::OpenWorld(f) => {
                let dir = app.services().paths.instance_dir(&inst).join("saves").join(f);
                open_path(app, &dir);
            }
            Action::OpenBackups(f) => {
                let dir = app.services().paths.world_backups_dir(&inst, &f);
                open_path(app, &dir);
            }
            Action::Delete(f) => {
                let svc = app.services().clone();
                match svc.safe.trash_dir(&svc.paths.instance_dir(&inst).join("saves").join(&f)) {
                    Ok(()) => app.toast(ToastKind::Success, format!("{f} moved to the recycle bin")),
                    Err(e) => app.toast(ToastKind::Error, e.to_string()),
                }
                app.refresh_worlds();
            }
            Action::Ask(c) => app.worlds_ui.confirm = Some(c),
            Action::CloseConfirm => app.worlds_ui.confirm = None,
            Action::SaveConfig => app.save_config(),
        }
    }
}
