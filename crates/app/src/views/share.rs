//! Export an instance (full zip, or `.mrpack` through the modpack creator)
//! and import an exported instance zip.

use std::path::PathBuf;

use eframe::egui::{self, RichText};
use mclaunch_core::LoaderKind;
use mclaunch_loaders::Software;

use crate::app::{McApp, Screen};
use crate::backend::JobDone;
use crate::instancezip::{self, ExportOptions, Manifest};
use crate::widgets;
use crate::worlds::{dir_size, human_size};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Full,
    Mrpack,
}

pub struct ExportDialog {
    pub instance: String,
    pub kind: ExportKind,
    pub opts: ExportOptions,
    /// Sizes of saves/, mods/, config/, packs, screenshots/.
    sizes: [u64; 5],
}

pub struct ImportDialog {
    pub path: PathBuf,
    pub manifest: Manifest,
    pub name: String,
}

fn software_for(kind: LoaderKind) -> Option<Software> {
    match kind {
        LoaderKind::Fabric => Some(Software::Fabric),
        LoaderKind::Quilt => Some(Software::Quilt),
        LoaderKind::Forge => Some(Software::Forge),
        LoaderKind::NeoForge => Some(Software::NeoForge),
        _ => None,
    }
}

impl McApp {
    pub fn open_export(&mut self, name: &str) {
        let dir = self.services().paths.instance_dir(name);
        let size = |sub: &[&str]| sub.iter().map(|s| dir_size(&dir.join(s))).sum::<u64>();
        self.export_dialog = Some(ExportDialog {
            instance: name.to_string(),
            kind: ExportKind::Full,
            opts: ExportOptions::default(),
            sizes: [
                size(&["saves"]),
                size(&["mods"]),
                size(&["config", "defaultconfigs", "kubejs"]),
                size(&["resourcepacks", "shaderpacks"]),
                size(&["screenshots"]),
            ],
        });
    }

    /// Ask for an instance zip or a modpack and open the right dialog.
    pub fn pick_instance_import(&mut self) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Import an instance or modpack")
            .add_filter("Instance or modpack", &["zip", "mrpack"])
            .pick_file();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            if let Some(f) = dialog.await {
                let p = f.path().to_path_buf();
                b.apply(move |app| app.open_instance_import(p));
            }
        });
    }

    /// An exported instance opens the import dialog; anything else is
    /// treated as a modpack.
    pub fn open_instance_import(&mut self, path: PathBuf) {
        match instancezip::peek(&path) {
            Some(manifest) => {
                let name = mclaunch_core::instance::unique_name(&self.services().paths, &manifest.name);
                self.import_dialog = Some(ImportDialog { path, manifest, name });
            }
            None => {
                self.screen = Screen::Modpacks;
                self.open_modpack(path);
            }
        }
    }

    fn run_export(&mut self, d: &ExportDialog) {
        let Some(inst) = self.instances.iter().find(|i| i.name == d.instance).cloned() else { return };
        if d.kind == ExportKind::Mrpack {
            self.open_pack_creator_for(&inst.name);
            return;
        }
        let opts = d.opts;
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Export instance")
            .set_file_name(format!("{}.zip", inst.name))
            .add_filter("Zip", &["zip"])
            .save_file();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let Some(f) = dialog.await else { return };
            let out = f.path().to_path_buf();
            b.apply(move |app| {
                app.backend.job(format!("Exporting {}", inst.name), move |j| async move {
                    let paths = j.services.paths.clone();
                    let o2 = out.clone();
                    let m = tokio::task::spawn_blocking(move || {
                        let file = std::fs::File::create(&o2)?;
                        instancezip::export(&paths, &inst, opts, std::io::BufWriter::new(file))
                    })
                    .await??;
                    let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
                    Ok(JobDone::msg(format!(
                        "Exported {} ({} files, {}) to {}",
                        m.name,
                        m.files,
                        human_size(size),
                        out.display()
                    )))
                });
            });
        });
    }

    fn run_import(&mut self, d: ImportDialog) {
        let runtimes = self.java.clone();
        self.backend.job(format!("Importing {}", d.name), move |j| async move {
            let (paths, safe) = (j.services.paths.clone(), j.services.safe.clone());
            let (p, n) = (d.path.clone(), d.name.clone());
            let mut cfg = tokio::task::spawn_blocking(move || instancezip::import(&paths, &safe, &p, &n))
                .await?
                .map_err(anyhow::Error::msg)?;
            // Install the game (and loader) now, so Play starts right away.
            let installed = j.services.paths.version_json(&cfg.version_id).is_file();
            let mut note = String::new();
            if !installed {
                match (software_for(cfg.loader), cfg.loader_version.clone()) {
                    (Some(sw), Some(v)) => {
                        let g = crate::views::loaders::install_game(&j.services, &runtimes, Some(sw), &cfg.mc_version, &v, &j.progress).await?;
                        cfg.version_id = g.version_id;
                        cfg.save(&j.services.paths, &j.services.safe)?;
                    }
                    (None, _) if cfg.loader == LoaderKind::Vanilla => {}
                    _ => note = format!(" Install {} for it on the Loaders screen.", cfg.loader.label()),
                }
            }
            let name = cfg.name.clone();
            j.backend.apply(move |app| {
                app.refresh_instances();
                app.select_instance(&name);
            });
            Ok(JobDone::msg(format!("Imported \"{}\".{note}", cfg.name)))
        });
    }
}

pub fn dialogs(app: &mut McApp, ctx: &egui::Context) {
    export_dialog(app, ctx);
    import_dialog(app, ctx);
}

fn export_dialog(app: &mut McApp, ctx: &egui::Context) {
    let pal = app.pal;
    let Some(d) = app.export_dialog.as_mut() else { return };
    let loader = app.instances.iter().find(|i| i.name == d.instance).map(|i| i.loader).unwrap_or_default();
    let mrpack_ok = software_for(loader).is_some();
    let mut open = true;
    let mut go = false;
    egui::Window::new(format!("Export \"{}\"", d.instance))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(440.0);
            let option = |ui: &mut egui::Ui, kind: ExportKind, cur: &mut ExportKind, title: &str, text: &str, enabled: bool| {
                ui.add_enabled_ui(enabled, |ui| {
                    let sel = *cur == kind;
                    let r = egui::Frame::new()
                        .fill(if sel { pal.panel_hi } else { pal.panel })
                        .stroke(egui::Stroke::new(if sel { 1.5_f32 } else { 1.0 }, if sel { pal.accent } else { pal.border }))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(RichText::new(title).strong());
                            ui.label(widgets::dim(text, &pal));
                        })
                        .response
                        .interact(egui::Sense::click());
                    if r.clicked() {
                        *cur = kind;
                    }
                });
            };
            option(ui, ExportKind::Full, &mut d.kind, "📦 Full instance (.zip)",
                "Everything needed to play it on another computer with mclaunch: settings, mods, configs and, if you want, worlds.", true);
            ui.add_space(6.0);
            option(ui, ExportKind::Mrpack, &mut d.kind, "📥 Modrinth modpack (.mrpack)",
                if mrpack_ok { "Small file that links mods from Modrinth; works in most launchers. Opens the modpack creator." } else { "Needs Fabric, Quilt, Forge or NeoForge." },
                mrpack_ok);
            ui.add_space(10.0);
            if d.kind == ExportKind::Full {
                widgets::section(ui, &pal, "Include", "");
                let rows: [(&mut bool, &str, u64); 5] = [
                    (&mut d.opts.worlds, "Worlds", d.sizes[0]),
                    (&mut d.opts.mods, "Mods", d.sizes[1]),
                    (&mut d.opts.config, "Configs", d.sizes[2]),
                    (&mut d.opts.packs, "Resource & shader packs", d.sizes[3]),
                    (&mut d.opts.screenshots, "Screenshots", d.sizes[4]),
                ];
                egui::Grid::new("export_parts").num_columns(2).spacing([24.0, 4.0]).show(ui, |ui| {
                    for (on, label, size) in rows {
                        ui.checkbox(on, label);
                        ui.label(widgets::dim(human_size(size), &pal));
                        ui.end_row();
                    }
                });
                ui.label(widgets::dim("Game options (options.txt) and the server list always come along; logs never do.", &pal));
                ui.add_space(8.0);
            }
            ui.horizontal(|ui| {
                let label = if d.kind == ExportKind::Full { "⬆ Export…" } else { "Open modpack creator" };
                if widgets::accent_button(ui, &pal, label).clicked() {
                    go = true;
                }
            });
        });
    if go {
        let d = app.export_dialog.take().expect("open");
        app.run_export(&d);
    } else if !open {
        app.export_dialog = None;
    }
}

fn import_dialog(app: &mut McApp, ctx: &egui::Context) {
    let pal = app.pal;
    let Some(d) = app.import_dialog.as_mut() else { return };
    let mut open = true;
    let mut go = false;
    egui::Window::new("Import instance")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(400.0);
            let m = &d.manifest;
            egui::Grid::new("import_info").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                let loader = match &m.loader_version {
                    Some(v) if m.loader != "Vanilla" => format!("{} {v}", m.loader),
                    _ => m.loader.clone(),
                };
                widgets::info_row(ui, &pal, "Minecraft", m.mc_version.clone());
                widgets::info_row(ui, &pal, "Loader", loader);
                let mut parts = Vec::new();
                for (on, what) in [(m.mods, "mods"), (m.config, "configs"), (m.packs, "packs"), (m.worlds, "worlds"), (m.screenshots, "screenshots")] {
                    if on {
                        parts.push(what);
                    }
                }
                widgets::info_row(ui, &pal, "Contains", format!("{} ({} files)", parts.join(", "), m.files));
                widgets::info_row(ui, &pal, "Made with", format!("mclaunch {}", m.launcher_version));
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(260.0));
            });
            let valid = mclaunch_core::instance::validate_name(&d.name);
            if let Err(e) = &valid {
                ui.label(RichText::new(e).color(pal.warn));
            }
            ui.label(widgets::dim("The game and loader are downloaded now, so you can press Play straight away.", &pal));
            ui.add_space(6.0);
            if ui.add_enabled(valid.is_ok(), widgets::accent_button_widget(&pal, "📥 Import")).clicked() {
                go = true;
            }
        });
    if go {
        let d = app.import_dialog.take().expect("open");
        app.run_import(d);
    } else if !open {
        app.import_dialog = None;
    }
}
