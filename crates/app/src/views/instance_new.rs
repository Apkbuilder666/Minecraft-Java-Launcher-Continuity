//! New instances only (not editing one, not modpacks): ✨ Guided setup
//! (version and mods → starting world → name) and the 🛠 Advanced form's
//! extra rows (mod loader and version, starting world). After the instance
//! is saved, a job installs the loader and makes the starting world (Survival,
//! Creative, Hardcore, OneBlock, Skyblock, …) with Minecraft's own server
//! (see `mclaunch_server::worldgen`).

use std::sync::Arc;

use eframe::egui::{self, RichText, Ui};
use mclaunch_core::instance::{InstanceConfig, LoaderKind};
use mclaunch_java::JavaPick;
use mclaunch_loaders::{LoaderVersion, Loaders, Software};
use mclaunch_server::presets::GameMode;
use mclaunch_server::worldgen::{self, WorldRequest};

use crate::app::{McApp, ToastKind};
use crate::backend::JobDone;
use crate::views::instances::InstanceDialog;
use crate::views::setup;
use crate::widgets;

/// Guided steps.
pub const STEPS: [&str; 3] = ["Version and mods", "Starting world", "Name"];

/// Mod loaders offered for new instances.
pub const LOADERS: [Software; 4] = [Software::Fabric, Software::Quilt, Software::Forge, Software::NeoForge];

#[derive(Debug, Clone, Default)]
pub struct NewSetup {
    pub advanced: bool,
    pub step: usize,
    /// `None`: vanilla.
    pub loader: Option<Software>,
    pub versions_for: Option<(Software, String)>,
    pub versions: Option<Result<Vec<LoaderVersion>, String>>,
    /// `None`: the recommended one.
    pub loader_version: Option<String>,
    /// `None`: no world (made in the game).
    pub world: Option<GameMode>,
    pub world_name: String,
    pub seed: String,
    /// Empty: the mode's.
    pub difficulty: String,
    pub eula: bool,
}

impl NewSetup {
    pub fn new() -> Self {
        Self {
            advanced: std::env::var("MCLAUNCH_NEW_INSTANCE").is_ok_and(|v| v == "advanced"),
            step: std::env::var("MCLAUNCH_NEW_INSTANCE_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(0),
            world_name: "New World".into(),
            ..Default::default()
        }
    }

    /// Is there more to do than saving the instance?
    pub fn has_work(&self) -> bool {
        self.loader.is_some() || self.world.is_some()
    }
}

fn loader_text(s: Option<Software>) -> &'static str {
    match s {
        None => "Minecraft as Mojang made it.",
        Some(Software::Fabric) => "Lightweight mods: performance (Sodium), minimaps, shaders with Iris.",
        Some(Software::Quilt) => "Works with most Fabric mods, with its own extras.",
        Some(Software::Forge) => "The classic loader for big content mods and modpacks.",
        Some(Software::NeoForge) => "The newer Forge, used by most new modpacks.",
        Some(_) => "",
    }
}

fn loader_icon(s: Option<Software>) -> &'static str {
    match s {
        None => "🌍",
        Some(Software::Fabric) => "🔗",
        Some(Software::Quilt) => "🔲",
        Some(Software::Forge) => "⚒",
        Some(_) => "🛠",
    }
}

/// The version is a plain Minecraft version (not a loader profile), so a
/// loader can be added.
fn plain_version(dlg: &InstanceDialog) -> bool {
    dlg.cfg.loader == LoaderKind::Vanilla && dlg.cfg.version_id == dlg.cfg.mc_version
}

/// Fetch the chosen loader's versions for the chosen Minecraft version.
pub fn poll_versions(app: &mut McApp, dlg: &mut InstanceDialog) {
    let mc = dlg.cfg.mc_version.clone();
    let Some(st) = dlg.setup.as_mut() else { return };
    let Some(sw) = st.loader else { return };
    if mc.is_empty() || st.versions_for.as_ref() == Some(&(sw, mc.clone())) {
        return;
    }
    st.versions_for = Some((sw, mc.clone()));
    st.versions = None;
    st.loader_version = None;
    let loaders = Loaders::new(app.services().installer());
    let b = app.backend.clone();
    app.backend.spawn(async move {
        let res = loaders.versions(sw, &mc).await.map(|(v, _)| v).map_err(|e| e.to_string());
        b.apply(move |app| {
            if let Some(st) = app.instance_dialog.as_mut().and_then(|d| d.setup.as_mut()) {
                if st.versions_for == Some((sw, mc)) {
                    if let Ok(v) = &res {
                        st.loader_version = recommended(v);
                    }
                    st.versions = Some(res);
                }
            }
        });
    });
}

fn recommended(v: &[LoaderVersion]) -> Option<String> {
    v.iter()
        .find(|x| x.recommended)
        .or_else(|| v.iter().find(|x| x.stable))
        .or(v.first())
        .map(|x| x.version.clone())
}

/// Loader cards (guided) or combos (advanced).
fn loader_picker(ui: &mut Ui, pal: &crate::theme::Palette, dlg: &mut InstanceDialog, cards: bool) {
    let plain = plain_version(dlg);
    let mc = dlg.cfg.mc_version.clone();
    let Some(st) = dlg.setup.as_mut() else { return };
    if !plain {
        st.loader = None;
        ui.label(widgets::dim("This version already has its mod loader.", pal));
        return;
    }
    let options: Vec<Option<Software>> = std::iter::once(None).chain(LOADERS.iter().copied().map(Some)).collect();
    if cards {
        let width = (ui.available_width() - 16.0) / 3.0;
        for row in options.chunks(3) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for o in row {
                    let title = o.map(|s| s.label()).unwrap_or("Vanilla");
                    if setup::card(ui, pal, width, loader_icon(*o), title, loader_text(*o), st.loader == *o, None) {
                        st.loader = *o;
                    }
                }
            });
            ui.add_space(6.0);
        }
    } else {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("new_loader")
                .selected_text(st.loader.map(|s| s.label()).unwrap_or("Vanilla"))
                .show_ui(ui, |ui| {
                    for o in &options {
                        ui.selectable_value(&mut st.loader, *o, o.map(|s| s.label()).unwrap_or("Vanilla"))
                            .on_hover_text(loader_text(*o));
                    }
                });
            if let Some(sw) = st.loader {
                match &st.versions {
                    None => {
                        ui.spinner();
                    }
                    Some(Err(e)) => {
                        ui.label(RichText::new(e).color(pal.danger));
                    }
                    Some(Ok(v)) if v.is_empty() => {
                        ui.label(RichText::new(format!("No {} for {mc}", sw.label())).color(pal.warn));
                    }
                    Some(Ok(v)) => {
                        let cur = st.loader_version.clone().unwrap_or_default();
                        let mut pick = None;
                        egui::ComboBox::from_id_salt("new_loader_version").selected_text(&cur).height(300.0).show_ui(ui, |ui| {
                            for x in v {
                                let label = if x.recommended { format!("{} ★", x.version) } else { x.version.clone() };
                                if ui.selectable_label(cur == x.version, label).clicked() {
                                    pick = Some(x.version.clone());
                                }
                            }
                        });
                        if pick.is_some() {
                            st.loader_version = pick;
                        }
                    }
                }
            }
        });
    }
    if let (Some(sw), Some(Ok(v))) = (st.loader, &st.versions) {
        if v.is_empty() {
            ui.label(RichText::new(format!("{} has no version for Minecraft {mc}: pick another version or loader.", sw.label())).color(pal.warn));
        }
    }
}

/// The guided steps. Returns `true` on Create.
pub fn guided(app: &McApp, ui: &mut Ui, dlg: &mut InstanceDialog) -> bool {
    let pal = app.pal;
    let release = setup::release_time(app, &dlg.cfg.mc_version);
    let step = dlg.setup.as_ref().map(|s| s.step).unwrap_or(0).min(STEPS.len() - 1);
    match step {
        0 => {
            setup::step_header(ui, &pal, 0, STEPS.len(), "Which Minecraft?", "The newest release is picked for you.");
            ui.horizontal(|ui| {
                ui.label("Version");
                ui.vertical(|ui| crate::views::instances::version_picker(app, ui, dlg));
            });
            ui.add_space(6.0);
            ui.label(RichText::new("Mods?").strong());
            loader_picker(ui, &pal, dlg, true);
        }
        1 => {
            setup::step_header(
                ui,
                &pal,
                1,
                STEPS.len(),
                "Start with a world?",
                "Made for this new instance before you play. OneBlock, Skyblock and Void need Minecraft 1.20 or newer.",
            );
            if let Some(st) = dlg.setup.as_mut() {
                egui::ScrollArea::vertical().id_salt("new_inst_modes").max_height(330.0).show(ui, |ui| {
                    setup::mode_cards(ui, &pal, &mut st.world, &release, Some(("No world", "Make your worlds in the game, as usual.")), 3);
                });
                if let Some(mode) = st.world {
                    ui.horizontal(|ui| {
                        ui.label("World name");
                        ui.add(egui::TextEdit::singleline(&mut st.world_name).desired_width(220.0));
                        if st.world_name.is_empty() || st.world_name == "New World" {
                            st.world_name = format!("{} world", mode.label());
                        }
                    });
                    setup::eula_box(
                        ui,
                        &pal,
                        &mut st.eula,
                        "The world is made by running Minecraft's own server once in the background, which needs its EULA.",
                    );
                }
            }
        }
        _ => {
            setup::step_header(ui, &pal, 2, STEPS.len(), "Name it", "");
            egui::Grid::new("new_inst_name").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut dlg.cfg.name).desired_width(300.0));
                ui.end_row();
                ui.label("Icon");
                ui.horizontal_wrapped(|ui| {
                    for icon in crate::views::instances::ICONS {
                        if ui.selectable_label(dlg.cfg.icon == *icon, RichText::new(*icon).size(18.0)).clicked() {
                            dlg.cfg.icon = icon.to_string();
                        }
                    }
                });
                ui.end_row();
                ui.label("Memory");
                ui.add(egui::Slider::new(&mut dlg.cfg.max_memory_mb, 1024..=16384).step_by(256.0).suffix(" MB"));
                ui.end_row();
            });
            if let Some(st) = &dlg.setup {
                widgets::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    let loader = st.loader.map(|s| format!(" with {}", s.label())).unwrap_or_default();
                    ui.label(format!("🌍 Minecraft {}{loader}", dlg.cfg.mc_version));
                    match st.world {
                        Some(m) => ui.label(format!("{} {} world \"{}\"", m.icon(), m.label(), st.world_name)),
                        None => ui.label("No world yet"),
                    };
                });
            }
        }
    }
    if let Some(e) = &dlg.error {
        ui.label(RichText::new(e).color(pal.danger));
    }
    ui.add_space(6.0);
    let mut create = false;
    ui.horizontal(|ui| {
        let Some(st) = dlg.setup.as_mut() else { return };
        if st.step > 0 && ui.button("◀ Back").clicked() {
            st.step -= 1;
            dlg.error = None;
        }
        if step + 1 == STEPS.len() {
            if widgets::accent_button(ui, &pal, "✔ Create instance").clicked() {
                create = true;
            }
        } else if widgets::accent_button(ui, &pal, "Next ▶").clicked() {
            dlg.error = match step {
                0 if dlg.cfg.version_id.is_empty() => Some("Choose a Minecraft version".into()),
                0 if st.loader.is_some() && matches!(&st.versions, Some(Ok(v)) if v.is_empty()) => {
                    Some(format!("{} has no version for this Minecraft", st.loader.map(|s| s.label()).unwrap_or("")))
                }
                1 => world_problem(st, &release),
                _ => None,
            };
            if dlg.error.is_none() {
                st.step += 1;
            }
        }
    });
    create
}

/// Why the starting world can't be made as set (or `None`).
pub fn world_problem(st: &NewSetup, release: &str) -> Option<String> {
    let mode = st.world?;
    if let Err(e) = mode.available(release) {
        return Some(e);
    }
    if !mclaunch_safety::is_plain_name(st.world_name.trim()) || st.world_name.trim().is_empty() {
        return Some("Give the world a name (letters, numbers, spaces)".into());
    }
    if !st.eula {
        return Some("Accept the Minecraft EULA to make the world".into());
    }
    None
}

/// The advanced form's rows for new instances: loader, starting world.
pub fn advanced_rows(app: &McApp, ui: &mut Ui, dlg: &mut InstanceDialog) {
    let pal = app.pal;
    let release = setup::release_time(app, &dlg.cfg.mc_version);
    ui.label("Mod loader");
    ui.vertical(|ui| loader_picker(ui, &pal, dlg, false));
    ui.end_row();
    let Some(st) = dlg.setup.as_mut() else { return };
    ui.label("Starting world");
    ui.vertical(|ui| {
        let label = st.world.map(|m| format!("{} {}", m.icon(), m.label())).unwrap_or_else(|| "None (make one in the game)".into());
        egui::ComboBox::from_id_salt("new_world_mode").selected_text(label).show_ui(ui, |ui| {
            ui.selectable_value(&mut st.world, None, "None (make one in the game)");
            for m in GameMode::ALL {
                let why = m.available(&release).err();
                let r = ui.add_enabled(why.is_none(), egui::SelectableLabel::new(st.world == Some(m), format!("{} {}", m.icon(), m.label())));
                let r = r.on_hover_text(m.description());
                if let Some(w) = why {
                    r.on_disabled_hover_text(w);
                } else if r.clicked() {
                    st.world = Some(m);
                }
            }
        });
        if let Some(mode) = st.world {
            egui::Grid::new("new_world_opts").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Name");
                if st.world_name.is_empty() || st.world_name == "New World" {
                    st.world_name = format!("{} world", mode.label());
                }
                ui.add(egui::TextEdit::singleline(&mut st.world_name).desired_width(220.0));
                ui.end_row();
                ui.label("Seed");
                ui.add(egui::TextEdit::singleline(&mut st.seed).hint_text("random").desired_width(220.0));
                ui.end_row();
                ui.label("Difficulty");
                let cur = if st.difficulty.is_empty() { "the mode's".to_string() } else { st.difficulty.clone() };
                egui::ComboBox::from_id_salt("new_world_difficulty").selected_text(cur).show_ui(ui, |ui| {
                    ui.selectable_value(&mut st.difficulty, String::new(), "the mode's");
                    for d in ["peaceful", "easy", "normal", "hard"] {
                        ui.selectable_value(&mut st.difficulty, d.to_string(), d);
                    }
                });
                ui.end_row();
            });
            setup::eula_box(
                ui,
                &pal,
                &mut st.eula,
                "The world is made by running Minecraft's own server once in the background, which needs its EULA.",
            );
        }
    });
    ui.end_row();
}

impl McApp {
    /// Save a new instance, then install its loader and make its starting
    /// world in the background.
    pub(crate) fn create_instance_with_setup(&mut self, cfg: InstanceConfig, st: NewSetup) {
        if let Err(e) = self.save_instance(&cfg) {
            self.toast(ToastKind::Error, e);
            return;
        }
        self.select_instance(&cfg.name);
        let runtimes = self.java.clone();
        let include_system = self.config.use_system_java;
        let auto_java = self.config.auto_install_java;
        let name = cfg.name.clone();
        self.backend.job(format!("Setting up {name}"), move |j| async move {
            let svc = j.services.clone();
            let mut cfg = cfg;
            let mc = cfg.mc_version.clone();
            let mut done = Vec::new();
            if let Some(sw) = st.loader {
                let version = match st.loader_version.clone() {
                    Some(v) => v,
                    None => {
                        let (v, _) = Loaders::new(svc.installer()).versions(sw, &mc).await?;
                        recommended(&v).ok_or_else(|| anyhow::anyhow!("{} has no version for Minecraft {mc}", sw.label()))?
                    }
                };
                let game = crate::views::loaders::install_game(&svc, &runtimes, Some(sw), &mc, &version, &j.progress).await?;
                cfg.version_id = game.version_id;
                cfg.mc_version = game.mc_version;
                cfg.loader = sw.loader_kind().unwrap_or_default();
                cfg.loader_version = game.loader_version;
                cfg.save(&svc.paths, &svc.safe)?;
                done.push(format!("{} {}", sw.label(), version));
            }
            if let Some(mode) = st.world {
                let resolved = svc.installer().ensure_json_chain(&cfg.mc_version, None).await?;
                let required = mclaunch_core::javareq::required_java(&resolved.merged);
                let release = resolved.merged.release_time.clone().unwrap_or_default();
                let mut runtimes = runtimes;
                if auto_java {
                    if let Some((report, note)) =
                        crate::javainstall::ensure_for_launch(&svc, &runtimes, required, &cfg.mc_version, include_system, &j.progress).await?
                    {
                        runtimes = report.runtimes.clone();
                        j.backend.apply(move |app| {
                            app.java = report.runtimes;
                            app.java_errors = report.errors;
                            app.toast(ToastKind::Success, note);
                        });
                    }
                }
                let java = match mclaunch_java::pick_runtime(&runtimes, required, &cfg.mc_version) {
                    JavaPick::Exact(r) | JavaPick::Compatible(r) => r.java_bin.clone(),
                    JavaPick::Missing(m) => anyhow::bail!("{m}"),
                };
                let mut extra = Vec::new();
                if !st.difficulty.is_empty() {
                    extra.push(("difficulty".to_string(), st.difficulty.clone()));
                }
                let world = st.world_name.trim().to_string();
                let req = WorldRequest { mc: cfg.mc_version.clone(), release_time: release, mode, name: world.clone(), seed: st.seed.trim().to_string(), extra };
                let dest = svc.paths.instance_dir(&cfg.name).join("saves").join(&world);
                let on_line: Arc<dyn Fn(String) + Send + Sync> = Arc::new(|l: String| tracing::debug!(target: "worldgen", "{l}"));
                worldgen::generate(&Loaders::new(svc.installer()), &java, &req, &dest, on_line, &j.progress).await?;
                done.push(format!("{} world \"{world}\"", mode.label()));
            }
            let n = cfg.name.clone();
            Ok(JobDone::msg(format!("{n} is ready: {}", done.join(", "))).then(move |app| {
                app.refresh_instances();
                app.select_instance(&n);
            }))
        });
    }
}
