//! Settings → Storage (what takes space, clean-up) and Settings → Backup &
//! restore (settings, skins, capes and instance settings in one file).

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Ui};

use crate::app::{McApp, ToastKind};
use crate::backend::JobDone;
use crate::settingsbackup::{self, Manifest, Parts};
use crate::storage::{self, Cleanup, GroupKind, Usage};
use crate::views::settings::open_path;
use crate::widgets;
use crate::worlds::human_size;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Storage,
    Backup,
}

pub struct SettingsUi {
    pub tab: SettingsTab,
    usage: Option<Usage>,
    measuring: bool,
    expanded: HashSet<GroupKind>,
    confirm: Option<(Cleanup, u64)>,
    export: Parts,
    import: Option<(PathBuf, Manifest, Parts)>,
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self {
            // developer aid (screenshots): open a tab at startup
            tab: match std::env::var("MCLAUNCH_SETTINGS_TAB").as_deref() {
                Ok("storage") => SettingsTab::Storage,
                Ok("backup") => SettingsTab::Backup,
                _ => SettingsTab::General,
            },
            usage: None,
            measuring: false,
            expanded: HashSet::new(),
            confirm: None,
            export: Parts::default(),
            import: None,
        }
    }
}

fn color(k: GroupKind) -> Color32 {
    match k {
        GroupKind::Worlds => Color32::from_rgb(0x5D, 0xBB, 0x63),
        GroupKind::Backups => Color32::from_rgb(0x2E, 0xA8, 0x9A),
        GroupKind::Instances => Color32::from_rgb(0x4A, 0x90, 0xD9),
        GroupKind::Downloads => Color32::from_rgb(0xE8, 0x9A, 0x3C),
        GroupKind::Versions => Color32::from_rgb(0x9B, 0x6B, 0xD6),
        GroupKind::Libraries => Color32::from_rgb(0x6C, 0x7A, 0x92),
        GroupKind::Java => Color32::from_rgb(0xB0, 0x7A, 0x52),
        GroupKind::Servers => Color32::from_rgb(0xD9, 0x5D, 0x9B),
        GroupKind::Cache => Color32::from_rgb(0xC9, 0xB8, 0x4A),
        GroupKind::Logs => Color32::from_rgb(0x8A, 0x8A, 0x8A),
    }
}

impl McApp {
    fn measure_storage(&mut self) {
        if self.settings_ui.measuring {
            return;
        }
        self.settings_ui.measuring = true;
        let paths = self.services().paths.clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let u = tokio::task::spawn_blocking(move || storage::measure(&paths)).await.unwrap_or_default();
            b.apply(move |app| {
                app.settings_ui.usage = Some(u);
                app.settings_ui.measuring = false;
            });
        });
    }

    fn run_cleanup(&mut self, c: Cleanup) {
        let keep = 1;
        self.backend.job(c.label(), move |j| async move {
            let (paths, safe) = (j.services.paths.clone(), j.services.safe.clone());
            let c2 = c.clone();
            let freed = tokio::task::spawn_blocking(move || storage::run(&paths, &safe, &c2, keep))
                .await?
                .map_err(anyhow::Error::msg)?;
            j.backend.apply(|app| {
                app.settings_ui.usage = None;
                app.refresh_installed();
            });
            Ok(JobDone::msg(format!("Freed {}", human_size(freed))))
        });
    }
}

// --------------------------------------------------------------- storage

pub fn storage(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    if app.settings_ui.usage.is_none() && !app.settings_ui.measuring {
        app.measure_storage();
    }
    let Some(u) = app.settings_ui.usage.clone() else {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Measuring the launcher folder…");
            });
        });
        return;
    };
    let mut action: Option<Cleanup> = None;
    let mut open: Option<PathBuf> = None;

    // Summary: total and a stacked bar.
    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(human_size(u.total)).size(24.0).strong());
            ui.label(widgets::dim("used by mclaunch", &pal));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if app.settings_ui.measuring {
                    ui.spinner();
                } else if ui.button("⟳ Measure again").clicked() {
                    app.settings_ui.usage = None;
                }
                if ui.button("📂 Open folder").clicked() {
                    open = Some(app.services().paths.root.clone());
                }
            });
        });
        ui.add_space(8.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 16.0), Sense::hover());
        ui.painter().rect_filled(rect, 8.0, pal.panel_hi);
        let mut x = rect.left();
        for g in u.groups.iter().filter(|g| g.bytes > 0) {
            let w = rect.width() * (g.bytes as f32 / u.total.max(1) as f32);
            if w < 1.0 {
                continue;
            }
            let seg = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + w, rect.bottom()));
            ui.painter().rect_filled(seg, 0.0, color(g.kind));
            x += w;
        }
        // round the ends again over the segments
        ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(2.0_f32, pal.panel), egui::StrokeKind::Outside);
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for g in u.groups.iter().filter(|g| g.bytes > 0) {
                let (r, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
                ui.painter().rect_filled(r, 3.0, color(g.kind));
                ui.label(RichText::new(format!("{} {}", g.kind.label(), human_size(g.bytes))).size(12.5));
                ui.add_space(8.0);
            }
        });
    });
    ui.add_space(10.0);

    // One row per group; click to see what is inside.
    for g in &u.groups {
        let expanded = app.settings_ui.expanded.contains(&g.kind);
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            let header = ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), Sense::hover());
                ui.painter().rect_filled(r, 3.0, color(g.kind));
                let arrow = if g.items.is_empty() { "  " } else if expanded { "⏷" } else { "⏵" };
                ui.label(RichText::new(format!("{arrow} {}", g.kind.label())).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(c) = &g.cleanup {
                        if ui.button("✨ Clean up…").on_hover_text(c.label()).clicked() {
                            action = Some(c.clone());
                        }
                    }
                    if let Some(p) = &g.path {
                        if ui.small_button("📂").on_hover_text("Open").clicked() {
                            open = Some(p.clone());
                        }
                    }
                    ui.label(RichText::new(human_size(g.bytes)).monospace());
                    let (bar, _) = ui.allocate_exact_size(egui::vec2(120.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(bar, 3.0, pal.panel_hi);
                    let frac = g.bytes as f32 / u.total.max(1) as f32;
                    let fill = egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * frac, bar.height()));
                    ui.painter().rect_filled(fill, 3.0, color(g.kind));
                });
            });
            let click = header.response.interact(Sense::click());
            if click.clicked() && !g.items.is_empty() {
                if expanded {
                    app.settings_ui.expanded.remove(&g.kind);
                } else {
                    app.settings_ui.expanded.insert(g.kind);
                }
            }
            ui.label(widgets::dim(g.kind.about(), &pal));
            if expanded {
                ui.add_space(4.0);
                egui::Grid::new(("storage_items", g.kind.label())).num_columns(3).striped(true).spacing([16.0, 4.0]).show(ui, |ui| {
                    for it in &g.items {
                        ui.horizontal(|ui| {
                            ui.label(&it.label);
                            if let Some(n) = &it.note {
                                widgets::badge(ui, n, pal.warn);
                            }
                        });
                        ui.label(RichText::new(human_size(it.bytes)).monospace().color(pal.dim));
                        ui.horizontal(|ui| {
                            if ui.small_button("📂").clicked() {
                                open = Some(it.path.clone());
                            }
                            if let Some(c) = &it.cleanup {
                                if ui.small_button("✨").on_hover_text(c.label()).clicked() {
                                    action = Some(c.clone());
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
            }
        });
        ui.add_space(6.0);
    }

    if let Some(c) = action {
        let estimate = estimate(&u, &c);
        app.settings_ui.confirm = Some((c, estimate));
    }
    if let Some(p) = open {
        open_path(app, &p);
    }
    confirm_window(app, ui.ctx());
}

/// Bytes a clean-up would free, from the measurement.
fn estimate(u: &Usage, c: &Cleanup) -> u64 {
    let find = |k: GroupKind| u.groups.iter().find(|g| g.kind == k);
    match c {
        Cleanup::Downloads(None) => find(GroupKind::Downloads).map(|g| g.bytes).unwrap_or(0),
        Cleanup::Downloads(Some(cat)) => find(GroupKind::Downloads).and_then(|g| g.items.iter().find(|i| &i.label == cat)).map(|i| i.bytes).unwrap_or(0),
        Cleanup::Version(v) => find(GroupKind::Versions).and_then(|g| g.items.iter().find(|i| &i.label == v)).map(|i| i.bytes).unwrap_or(0),
        Cleanup::UnusedVersions(list) => find(GroupKind::Versions)
            .map(|g| g.items.iter().filter(|i| list.contains(&i.label)).map(|i| i.bytes).sum())
            .unwrap_or(0),
        Cleanup::ExtractedJava => find(GroupKind::Java).and_then(|g| g.items.get(1)).map(|i| i.bytes).unwrap_or(0),
        Cleanup::Cache => find(GroupKind::Cache).map(|g| g.bytes).unwrap_or(0),
        Cleanup::OldLogs | Cleanup::ThinBackups(_) => 0,
    }
}

fn confirm_window(app: &mut McApp, ctx: &egui::Context) {
    let pal = app.pal;
    let Some((c, bytes)) = app.settings_ui.confirm.clone() else { return };
    let mut decision = None;
    egui::Window::new("Clean up")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_max_width(400.0);
            ui.label(RichText::new(c.label()).strong());
            if let Cleanup::UnusedVersions(list) = &c {
                ui.label(widgets::dim(list.join(", "), &pal));
            }
            ui.add_space(4.0);
            ui.label(c.effect());
            if bytes > 0 {
                ui.label(RichText::new(format!("Frees about {}", human_size(bytes))).color(pal.accent));
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if widgets::accent_button(ui, &pal, "✨ Clean up").clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
    if let Some(yes) = decision {
        app.settings_ui.confirm = None;
        if yes {
            app.run_cleanup(c);
        }
    }
}

// ---------------------------------------------------------------- backup

pub fn backup(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut do_export = false;
    let mut pick = false;
    let mut do_import = false;
    let mut cancel_import = false;
    let skins = app.skin_names().len();
    let capes = std::fs::read_dir(app.services().paths.capes_dir()).map(|r| r.count()).unwrap_or(0);
    let instances = app.instances.len();

    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        widgets::section(ui, &pal, "Export", "One small file with your setup, to move to another computer or keep safe. Game files and worlds are not included (use Worlds or instance export for those).");
        let p = &mut app.settings_ui.export;
        ui.checkbox(&mut p.config, "Launcher settings (theme, profiles, servers list, defaults)");
        ui.add_enabled_ui(p.config, |ui| {
            ui.indent("key", |ui| {
                ui.checkbox(&mut p.include_key, "Include my CurseForge API key").on_hover_text("Leave this off if you will share the file");
            });
        });
        ui.checkbox(&mut p.skins, format!("Skins ({skins})"));
        ui.checkbox(&mut p.capes, format!("Capes ({capes})"));
        ui.checkbox(&mut p.instances, format!("Instance settings ({instances}): version, loader, memory, Java, game options"));
        ui.add_space(6.0);
        let any = p.config || p.skins || p.capes || p.instances;
        if ui.add_enabled(any, widgets::accent_button_widget(&pal, "⬆ Export…")).clicked() {
            do_export = true;
        }
    });
    ui.add_space(10.0);

    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        widgets::section(ui, &pal, "Import", "Skins and capes are added next to yours (nothing is replaced). Missing instances are created; their game files download when you press Play.");
        match &mut app.settings_ui.import {
            None => {
                if ui.button("📥 Choose a backup file…").clicked() {
                    pick = true;
                }
            }
            Some((path, m, parts)) => {
                ui.label(RichText::new(path.file_name().unwrap_or_default().to_string_lossy()).strong());
                ui.label(widgets::dim(format!("Made with mclaunch {} on {}", m.launcher_version, m.created.get(..10).unwrap_or(&m.created)), &pal));
                ui.add_space(4.0);
                ui.add_enabled(m.config, egui::Checkbox::new(&mut parts.config, "Launcher settings (replaces your current settings)"));
                ui.add_enabled(m.skins > 0, egui::Checkbox::new(&mut parts.skins, format!("Skins ({})", m.skins)));
                ui.add_enabled(m.capes > 0, egui::Checkbox::new(&mut parts.capes, format!("Capes ({})", m.capes)));
                let names = if m.instances.len() > 4 {
                    format!("{}, …", m.instances[..4].join(", "))
                } else {
                    m.instances.join(", ")
                };
                ui.add_enabled(
                    !m.instances.is_empty(),
                    egui::Checkbox::new(&mut parts.instances, format!("Instance settings ({}): {names}", m.instances.len())),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if widgets::accent_button(ui, &pal, "📥 Import").clicked() {
                        do_import = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_import = true;
                    }
                });
            }
        }
    });

    if do_export {
        let parts = app.settings_ui.export;
        let config = app.config.clone();
        let name = format!("mclaunch-settings-{}.zip", chrono::Local::now().format("%Y-%m-%d"));
        let dialog = rfd::AsyncFileDialog::new().set_title("Export settings").set_file_name(name).add_filter("Zip", &["zip"]).save_file();
        let b = app.backend.clone();
        app.backend.spawn(async move {
            let Some(f) = dialog.await else { return };
            let out = f.path().to_path_buf();
            b.apply(move |app| {
                app.backend.job("Exporting settings", move |j| async move {
                    let paths = j.services.paths.clone();
                    let o2 = out.clone();
                    let m = tokio::task::spawn_blocking(move || settingsbackup::export(&paths, &config, parts, std::fs::File::create(&o2)?)).await??;
                    Ok(JobDone::msg(format!(
                        "Saved {} ({} skins, {} capes, {} instances)",
                        out.display(),
                        m.skins,
                        m.capes,
                        m.instances.len()
                    )))
                });
            });
        });
    }
    if pick {
        let dialog = rfd::AsyncFileDialog::new().set_title("Import settings").add_filter("mclaunch settings", &["zip"]).pick_file();
        let b = app.backend.clone();
        app.backend.spawn(async move {
            let Some(f) = dialog.await else { return };
            let p = f.path().to_path_buf();
            b.apply(move |app| match settingsbackup::peek(&p) {
                Some(m) => {
                    let parts = Parts { config: m.config, include_key: true, skins: m.skins > 0, capes: m.capes > 0, instances: !m.instances.is_empty() };
                    app.settings_ui.import = Some((p, m, parts));
                }
                None => app.toast(ToastKind::Error, "That file is not an mclaunch settings backup"),
            });
        });
    }
    if cancel_import {
        app.settings_ui.import = None;
    }
    if do_import {
        if let Some((path, _, parts)) = app.settings_ui.import.take() {
            let current = app.config.clone();
            app.backend.job("Importing settings", move |j| async move {
                let (paths, safe) = (j.services.paths.clone(), j.services.safe.clone());
                let r = tokio::task::spawn_blocking(move || settingsbackup::import(&paths, &safe, &path, parts, &current))
                    .await?
                    .map_err(anyhow::Error::msg)?;
                let msg = r.summary();
                Ok(JobDone::msg(msg).then(move |app| {
                    if let Some(c) = r.config {
                        app.config = c;
                        app.save_config();
                        let ctx = app.backend.ctx();
                        app.apply_theme(&ctx);
                    }
                    app.refresh_instances();
                    app.reload_skins();
                    app.reload_capes();
                }))
            });
        }
    }
}
