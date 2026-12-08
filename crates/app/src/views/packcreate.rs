//! Modpacks → Create: build a Modrinth `.mrpack`, a CurseForge zip or a plain
//! zip from mods you pick (and, optionally, an instance's mods and configs).

use std::collections::HashSet;
use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, RichText, Ui};
use mclaunch_core::instance::LoaderKind;
use mclaunch_core::manifest::VersionType;
use mclaunch_loaders::modpack::create::{self, CreateFormat, CreateReport, PackMod, PackSpec, EXTRA_CHOICES};
use mclaunch_loaders::modpack::{pick_loader_version, software};
use mclaunch_loaders::mods::{self, ProjectRef, SearchHit, Source, Target};
use mclaunch_loaders::Loaders;

use crate::app::{McApp, ToastKind};
use crate::backend::JobDone;
use crate::widgets;

const LOADERS: [LoaderKind; 4] = [LoaderKind::Fabric, LoaderKind::Quilt, LoaderKind::Forge, LoaderKind::NeoForge];

pub struct PackCreateUi {
    pub open: bool,
    format: CreateFormat,
    name: String,
    version: String,
    author: String,
    summary: String,
    /// Instance the mods/configs were taken from.
    base: Option<String>,
    mc: String,
    loader: LoaderKind,
    loader_version: String,
    loader_versions: Vec<String>,
    /// (mc, loader) the list above is for.
    versions_for: Option<(String, LoaderKind)>,
    versions_loading: bool,
    mods: Vec<PackMod>,
    /// Minecraft version + loader the mods were picked for.
    mods_for: Option<(String, LoaderKind)>,
    extras: HashSet<String>,
    source: Source,
    query: String,
    results: Vec<SearchHit>,
    searching: bool,
    /// (source, mc, loader) of the shown results.
    searched_for: Option<(Source, String, LoaderKind, String)>,
    search_error: Option<String>,
    adding: HashSet<String>,
    cf_id: String,
    building: bool,
    last: Option<CreateReport>,
}

impl Default for PackCreateUi {
    fn default() -> Self {
        Self {
            // developer aid (screenshots): open the creator at startup
            open: std::env::var_os("MCLAUNCH_CREATE_PACK").is_some(),
            format: CreateFormat::Modrinth,
            name: "My Modpack".into(),
            version: "1.0.0".into(),
            author: String::new(),
            summary: String::new(),
            base: None,
            mc: String::new(),
            loader: LoaderKind::Fabric,
            loader_version: String::new(),
            loader_versions: Vec::new(),
            versions_for: None,
            versions_loading: false,
            mods: Vec::new(),
            mods_for: None,
            extras: HashSet::new(),
            source: Source::Modrinth,
            query: String::new(),
            results: Vec::new(),
            searching: false,
            searched_for: None,
            search_error: None,
            adding: HashSet::new(),
            cf_id: String::new(),
            building: false,
            last: None,
        }
    }
}

impl McApp {
    /// Open Modpacks → Create with an instance's mods, as a `.mrpack`.
    pub fn open_pack_creator_for(&mut self, name: &str) {
        self.pack_create.open = true;
        self.pack_create.format = CreateFormat::Modrinth;
        self.pack_create.name = "My Modpack".into();
        self.pack_from_instance(name);
        self.screen = crate::app::Screen::Modpacks;
    }

    /// Take Minecraft version, loader, mods and configs from an instance.
    fn pack_from_instance(&mut self, name: &str) {
        let Some(inst) = self.instances.iter().find(|i| i.name == name).cloned() else { return };
        let dir = inst.dir(&self.services().paths);
        let installed = mods::list_installed(&dir);
        let st = &mut self.pack_create;
        st.base = Some(inst.name.clone());
        st.mc = inst.mc_version.clone();
        if LOADERS.contains(&inst.loader) {
            st.loader = inst.loader;
            st.loader_version = inst.loader_version.clone().unwrap_or_default();
        }
        st.mods = installed
            .iter()
            .filter(|m| m.enabled)
            .map(|m| PackMod::from_installed(&dir.join("mods").join(&m.file), &m.name, &m.version, m.record.as_ref()))
            .collect();
        st.mods_for = Some((st.mc.clone(), st.loader));
        st.extras = ["config".to_string()].into_iter().filter(|e| dir.join(e).exists()).collect();
        if st.name == "My Modpack" {
            st.name = inst.name.clone();
        }
        st.versions_for = None;
        st.searched_for = None;
        let n = st.mods.len();
        self.toast(ToastKind::Info, format!("Took {n} mod(s) from {}", inst.name));
    }

    fn pack_load_loader_versions(&mut self) {
        let st = &mut self.pack_create;
        let key = (st.mc.clone(), st.loader);
        if st.mc.is_empty() || st.versions_loading || st.versions_for.as_ref() == Some(&key) {
            return;
        }
        let Some(sw) = software(st.loader) else { return };
        st.versions_loading = true;
        st.versions_for = Some(key.clone());
        let svc = self.services().clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let l = Loaders::new(svc.installer());
            let res = l.versions(sw, &key.0).await;
            b.apply(move |app| {
                let st = &mut app.pack_create;
                st.versions_loading = false;
                if st.versions_for.as_ref() != Some(&key) {
                    return;
                }
                match res {
                    Ok((list, _)) => {
                        let keep = list.iter().any(|v| v.version == st.loader_version);
                        if !keep {
                            st.loader_version = pick_loader_version(&list, key.1, &key.0, None, None).unwrap_or_default();
                        }
                        st.loader_versions = list.into_iter().map(|v| v.version).collect();
                    }
                    Err(e) => {
                        st.loader_versions.clear();
                        app.toast(ToastKind::Error, format!("Could not list {} versions: {e}", key.1.label()));
                    }
                }
            });
        });
    }

    fn pack_search(&mut self) {
        let st = &mut self.pack_create;
        if st.mc.is_empty() {
            return;
        }
        let (source, query, mc, loader) = (st.source, st.query.clone(), st.mc.clone(), st.loader);
        st.searching = true;
        st.search_error = None;
        st.searched_for = Some((source, mc.clone(), loader, query.clone()));
        let key = self.config.curseforge_key();
        let svc = self.services().clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let l = Loaders::new(svc.installer());
            let res = mods::search(&l, key.as_deref(), source, &query, Some((loader, mc.as_str()))).await;
            b.apply(move |app| {
                let st = &mut app.pack_create;
                st.searching = false;
                match res {
                    Ok(h) => st.results = h,
                    Err(e) => {
                        st.results.clear();
                        st.search_error = Some(e.to_string());
                    }
                }
            });
        });
    }

    /// Resolve the right file for the pack's version + loader, and its
    /// required dependencies, and add them.
    fn pack_add(&mut self, project: ProjectRef) {
        let st = &mut self.pack_create;
        let id = format!("{:?}:{}", project.source, project.id);
        if !st.adding.insert(id.clone()) {
            return;
        }
        let target = Target { dir: PathBuf::new(), loader: st.loader, mc: st.mc.clone() };
        let (target_mc, target_loader) = (st.mc.clone(), st.loader);
        let key = self.config.curseforge_key();
        let title = if project.title.is_empty() { project.id.clone() } else { project.title.clone() };
        self.backend.job(format!("Adding {title} to the pack"), move |j| async move {
            let l = Loaders::new(j.services.installer());
            let res: anyhow::Result<Vec<PackMod>> = async {
                let mut out: Vec<PackMod> = Vec::new();
                let mut queue = vec![(project.clone(), false, 0usize)];
                let mut seen = HashSet::new();
                while let Some((p, dep, depth)) = queue.pop() {
                    if !seen.insert((p.source, p.id.clone())) || depth > 4 {
                        continue;
                    }
                    match mods::resolve(&l, key.as_deref(), &p, &target).await? {
                        Some(f) => {
                            for d in &f.deps {
                                queue.push((d.clone(), true, depth + 1));
                            }
                            out.push(PackMod::from_file(&f, dep));
                        }
                        None if !dep => anyhow::bail!(
                            "{title} has no version for Minecraft {} with {}",
                            target.mc,
                            target.loader.label()
                        ),
                        None => {}
                    }
                }
                Ok(out)
            }
            .await;
            let id2 = id.clone();
            j.backend.apply(move |app| {
                app.pack_create.adding.remove(&id2);
            });
            let found = res?;
            Ok(JobDone::quiet().then(move |app| {
                let st = &mut app.pack_create;
                if st.mods.is_empty() {
                    st.mods_for = Some((target_mc.clone(), target_loader));
                }
                let mut added = Vec::new();
                for m in found {
                    if !st.mods.iter().any(|x| x.same_as(&m)) {
                        added.push(m.title.clone());
                        st.mods.push(m);
                    }
                }
                if added.is_empty() {
                    app.toast(ToastKind::Info, "Already in the pack");
                } else {
                    app.toast(ToastKind::Success, format!("Added {}", added.join(", ")));
                }
            }))
        });
    }

    fn pack_build(&mut self) {
        let st = &self.pack_create;
        let spec = PackSpec {
            format: st.format,
            name: st.name.trim().to_string(),
            version: st.version.trim().to_string(),
            author: st.author.trim().to_string(),
            summary: st.summary.trim().to_string(),
            mc: st.mc.clone(),
            loader: st.loader,
            loader_version: st.loader_version.clone(),
            mods: st.mods.clone(),
            extras_from: st.base.as_ref().map(|n| self.services().paths.instance_dir(n)),
            extras: st.extras.iter().cloned().collect(),
        };
        if let Err(e) = create::check(&spec) {
            self.toast(ToastKind::Error, e);
            return;
        }
        let safe_name: String = spec
            .name
            .chars()
            .map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' })
            .collect();
        let file = format!("{}-{}.{}", safe_name.trim(), spec.version, spec.format.extension());
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Save modpack")
            .set_file_name(file)
            .add_filter(spec.format.label(), &[spec.format.extension()])
            .save_file();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let Some(handle) = dialog.await else { return };
            let out = handle.path().to_path_buf();
            b.apply(move |app| app.pack_write(spec, out));
        });
    }

    fn pack_write(&mut self, spec: PackSpec, out: PathBuf) {
        self.pack_create.building = true;
        self.backend.job(format!("Creating {}", spec.name), move |j| async move {
            let l = Loaders::new(j.services.installer());
            let res = create::create(&l, &spec, &out, &j.progress).await;
            j.backend.apply(|app| app.pack_create.building = false);
            let rep = res?;
            let msg = format!("Saved {}", rep.path.display());
            Ok(JobDone::msg(msg).then(move |app| app.pack_create.last = Some(rep)))
        });
    }
}

pub fn show(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    if app.pack_create.author.is_empty() {
        app.pack_create.author = app.config.active_username().unwrap_or_default().to_string();
    }
    if app.pack_create.mc.is_empty() {
        if let Some(m) = &app.manifest {
            app.pack_create.mc = m.latest.release.clone();
        }
    }
    app.pack_load_loader_versions();
    // popular mods for the pack's version + loader
    let st = &app.pack_create;
    let want = (st.source, st.mc.clone(), st.loader, st.query.clone());
    let can_list = st.source == Source::Modrinth || app.config.curseforge_key().is_some();
    if can_list && !st.searching && !st.mc.is_empty() && st.searched_for.as_ref().is_none_or(|s| s.0 != want.0 || s.1 != want.1 || s.2 != want.2) {
        app.pack_search();
    }

    let mut from_instance: Option<String> = None;
    let mut add: Option<ProjectRef> = None;
    let mut remove: Option<usize> = None;
    let mut search = false;
    let mut build = false;

    egui::ScrollArea::vertical().id_salt("packcreate").auto_shrink([false, false]).show(ui, |ui| {
        let releases: Vec<String> = app
            .manifest
            .as_ref()
            .map(|m| m.versions.iter().filter(|v| v.kind == VersionType::Release).map(|v| v.id.clone()).collect())
            .unwrap_or_default();
        let instances: Vec<(String, String)> = app
            .instances
            .iter()
            .filter(|i| i.loader.uses_mods_folder())
            .map(|i| (i.name.clone(), format!("{} (MC {} · {})", i.name, i.mc_version, i.loader.label())))
            .collect();
        let st = &mut app.pack_create;

        // 1. format
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("1. Format").strong());
            ui.horizontal(|ui| {
                for f in CreateFormat::ALL {
                    ui.selectable_value(&mut st.format, f, f.label());
                }
            });
            ui.label(widgets::dim(
                match st.format {
                    CreateFormat::Modrinth => "Works in the Modrinth App, Prism, ATLauncher and mclaunch. Modrinth mods are linked; others are put inside the pack.",
                    CreateFormat::CurseForge => "Works in the CurseForge app, Prism and mclaunch. CurseForge mods are linked; others are put inside the pack.",
                    CreateFormat::Zip => "A zip of the game folder (mods/, config/…): unzip it into a .minecraft folder. It doesn't record the Minecraft version or loader.",
                },
                &pal,
            ));
        });
        ui.add_space(8.0);

        // 2. details + game
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("2. Details").strong());
            egui::Grid::new("pack_details").num_columns(4).spacing([10.0, 8.0]).show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut st.name).desired_width(220.0));
                ui.label("Version");
                ui.add(egui::TextEdit::singleline(&mut st.version).desired_width(100.0));
                ui.end_row();
                ui.label("Author");
                ui.add(egui::TextEdit::singleline(&mut st.author).desired_width(220.0));
                ui.label("Summary");
                ui.add(egui::TextEdit::singleline(&mut st.summary).desired_width(220.0).hint_text("optional"));
                ui.end_row();
                ui.label("Minecraft");
                egui::ComboBox::from_id_salt("pack_mc")
                    .selected_text(if st.mc.is_empty() { "choose".into() } else { st.mc.clone() })
                    .height(300.0)
                    .show_ui(ui, |ui| {
                        for v in &releases {
                            if ui.selectable_label(&st.mc == v, v).clicked() && &st.mc != v {
                                st.mc = v.clone();
                            }
                        }
                    });
                ui.label("Loader");
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("pack_loader").selected_text(st.loader.label()).show_ui(ui, |ui| {
                        for l in LOADERS {
                            ui.selectable_value(&mut st.loader, l, l.label());
                        }
                    });
                    if st.versions_loading {
                        ui.spinner();
                    } else {
                        egui::ComboBox::from_id_salt("pack_loader_v")
                            .selected_text(if st.loader_version.is_empty() { "version".into() } else { st.loader_version.clone() })
                            .height(300.0)
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for v in st.loader_versions.iter().take(200) {
                                    ui.selectable_value(&mut st.loader_version, v.clone(), v);
                                }
                            });
                    }
                });
                ui.end_row();
            });
            ui.horizontal(|ui| {
                ui.label(widgets::dim("Start from an instance:", &pal));
                egui::ComboBox::from_id_salt("pack_base")
                    .selected_text(st.base.clone().unwrap_or_else(|| "none".into()))
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for (n, label) in &instances {
                            if ui.selectable_label(st.base.as_ref() == Some(n), label).clicked() {
                                from_instance = Some(n.clone());
                            }
                        }
                    })
                    .response
                    .on_hover_text("Copies the instance's Minecraft version, loader and enabled mods");
            });
            if st.base.is_some() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(widgets::dim("Also include:", &pal));
                    for e in EXTRA_CHOICES {
                        let mut on = st.extras.contains(e);
                        if ui.checkbox(&mut on, e).changed() {
                            if on {
                                st.extras.insert(e.to_string());
                            } else {
                                st.extras.remove(e);
                            }
                        }
                    }
                });
            }
        });
        ui.add_space(8.0);

        // 3. mods
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("3. Mods ({})", st.mods.len())).strong());
                if !st.mods.is_empty() && ui.small_button("Clear").clicked() {
                    st.mods.clear();
                }
            });
            if st.mods.is_empty() {
                st.mods_for = None;
                ui.label(widgets::dim("Add mods from the list below, or start from an instance.", &pal));
            } else if let Some((mc, l)) = &st.mods_for {
                if mc != &st.mc || *l != st.loader {
                    ui.label(RichText::new(format!(
                        "⚠ These mods were picked for Minecraft {mc} · {}. Clear them and add them again for {} · {}.",
                        l.label(), st.mc, st.loader.label()
                    )).color(pal.danger));
                }
            }
            let fmt = st.format;
            egui::Grid::new("pack_mods").num_columns(4).striped(true).spacing([12.0, 4.0]).show(ui, |ui| {
                for (i, m) in st.mods.iter().enumerate() {
                    ui.add(egui::Label::new(RichText::new(&m.title).strong()).truncate()).on_hover_text(&m.file_name);
                    let (label, color) = match m.source {
                        Source::Modrinth => ("Modrinth", pal.accent),
                        Source::CurseForge => ("CurseForge", pal.warn),
                        Source::Local => ("Local jar", pal.dim),
                    };
                    ui.horizontal(|ui| {
                        widgets::badge(ui, label, color);
                        if m.dependency {
                            widgets::badge(ui, "dependency", pal.dim);
                        }
                    });
                    ui.label(widgets::dim(if fmt.links(m.source) { "linked" } else { "inside the pack" }, &pal));
                    if ui.small_button("🗑").on_hover_text("Remove from the pack").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
            let embedded = st.mods.iter().filter(|m| !fmt.links(m.source)).count();
            if embedded > 0 && fmt != CreateFormat::Zip {
                ui.label(RichText::new(format!(
                    "{embedded} mod(s) will be put inside the pack because a {} pack can only link {} files. Only share packs with mods you're allowed to redistribute.",
                    if fmt == CreateFormat::Modrinth { "Modrinth" } else { "CurseForge" },
                    if fmt == CreateFormat::Modrinth { "Modrinth" } else { "CurseForge" },
                )).color(pal.warn));
            }
        });
        ui.add_space(8.0);

        // add mods
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(format!("Add mods for Minecraft {} · {}", st.mc, st.loader.label())).strong());
            ui.horizontal(|ui| {
                for s in [Source::Modrinth, Source::CurseForge] {
                    if ui.selectable_value(&mut st.source, s, s.label()).clicked() {
                        search = true;
                    }
                }
                let r = ui.add(egui::TextEdit::singleline(&mut st.query).hint_text("Search mods…").desired_width(260.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    search = true;
                }
                if ui.button("🔎 Search").clicked() {
                    search = true;
                }
                if st.searching {
                    ui.spinner();
                }
            });
            if st.source == Source::CurseForge {
                ui.horizontal(|ui| {
                    ui.label(widgets::dim("CurseForge project ID:", &pal));
                    ui.add(egui::TextEdit::singleline(&mut st.cf_id).desired_width(110.0));
                    let id = st.cf_id.trim().to_string();
                    if ui.add_enabled(!id.is_empty() && id.chars().all(|c| c.is_ascii_digit()), egui::Button::new("+ Add")).clicked() {
                        add = Some(ProjectRef { source: Source::CurseForge, id, title: String::new() });
                    }
                });
            }
            if let Some(e) = &st.search_error {
                ui.label(RichText::new(e).color(pal.danger));
            }
            for hit in st.results.iter().take(40) {
                ui.horizontal(|ui| {
                    let inpack = st.mods.iter().any(|m| m.source == hit.project.source && m.project_id == hit.project.id);
                    let id = format!("{:?}:{}", hit.project.source, hit.project.id);
                    if st.adding.contains(&id) {
                        ui.spinner();
                    } else if inpack {
                        ui.label(RichText::new("✔ added").color(pal.accent));
                    } else if ui.button("+ Add").clicked() {
                        add = Some(hit.project.clone());
                    }
                    ui.label(RichText::new(&hit.project.title).strong());
                    ui.add(egui::Label::new(widgets::dim(&hit.description, &pal)).truncate());
                });
            }
        });
        ui.add_space(8.0);

        // 4. create
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("4. Create").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if st.building {
                        ui.spinner();
                    } else if widgets::accent_button(ui, &pal, &format!("💾 Create {}", st.format.label())).clicked() {
                        build = true;
                    }
                });
            });
            if let Some(r) = &st.last {
                ui.label(RichText::new(format!("✔ Saved {}", r.path.display())).color(pal.accent));
                ui.label(widgets::dim(
                    format!("{} linked, {} inside the pack{}", r.linked, r.embedded.len(),
                        if r.skipped.is_empty() { String::new() } else { format!(", {} skipped", r.skipped.len()) }),
                    &pal,
                ));
                for s in &r.skipped {
                    ui.label(RichText::new(format!("⚠ {s}")).color(pal.warn));
                }
                if ui.button("📂 Show in folder").clicked() {
                    if let Some(dir) = r.path.parent() {
                        let _ = open::that_detached(dir);
                    }
                }
            }
        });
    });

    if let Some(n) = from_instance {
        app.pack_from_instance(&n);
    }
    if let Some(i) = remove {
        if i < app.pack_create.mods.len() {
            app.pack_create.mods.remove(i);
        }
    }
    if let Some(p) = add {
        app.pack_add(p);
    }
    if search && !app.pack_create.searching {
        app.pack_search();
    }
    if build {
        app.pack_build();
    }
}

