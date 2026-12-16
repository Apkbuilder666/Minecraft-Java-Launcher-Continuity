//! Cape mode of the skin editor: make and paint capes in 3D on the player,
//! start from ten ready-made designs, save them as 64×32 PNGs in `capes/`,
//! and wear a cape's design on the elytra in game.

use super::*;
use crate::cape;

pub struct CapeEntry {
    pub name: String,
    pub image: SkinImage,
}

pub struct CapeState {
    pub(super) loaded: bool,
    pub library: Vec<CapeEntry>,
    pub editing: Option<Editing>,
    pub(super) model: Arc<Model>,
    pub(super) elytra_model: Arc<Model>,
    /// Show (and paint) the elytra instead of the cape.
    pub(super) elytra: bool,
    pub(super) templates_open: bool,
    /// Show the cape on the player (else the cape alone).
    pub(super) show_player: bool,
    /// The skin editor's camera while in the other mode.
    pub(super) camera: Camera,
}

impl Default for CapeState {
    fn default() -> Self {
        Self {
            loaded: false,
            library: Vec::new(),
            editing: None,
            model: Arc::new(Model::cape()),
            elytra_model: Arc::new(Model::elytra()),
            // developer aid (screenshots): start on the elytra
            elytra: std::env::var_os("MCLAUNCH_ELYTRA").is_some(),
            // developer aid (screenshots): open the templates at startup
            templates_open: std::env::var_os("MCLAUNCH_CAPE_TEMPLATES").is_some(),
            show_player: true,
            camera: back_camera(),
        }
    }
}

/// Looking at the player's back, a little from the side.
pub fn back_camera() -> Camera {
    Camera {
        yaw: std::f32::consts::PI - 0.5,
        pitch: 0.2,
        distance: 58.0,
        target_y: 16.0,
    }
}

// ---------------------------------------------------------------- storage

fn cape_path(paths: &LauncherPaths, name: &str) -> PathBuf {
    paths.capes_dir().join(format!("{name}.png"))
}

/// Every `capes/*.png`; files that are not capes are reported.
pub fn load_library(paths: &LauncherPaths) -> (Vec<CapeEntry>, Vec<String>) {
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let Ok(rd) = std::fs::read_dir(paths.capes_dir()) else {
        return (out, errors);
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_png(p))
        .collect();
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    for path in files {
        let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|b| cape::decode(&b)) {
            Ok(image) => out.push(CapeEntry { name, image }),
            Err(e) => errors.push(format!("capes/{name}.png: {e}")),
        }
    }
    (out, errors)
}

/// One saved cape by name.
pub fn load_cape(paths: &LauncherPaths, name: &str) -> Result<SkinImage, String> {
    let bytes = std::fs::read(cape_path(paths, name)).map_err(|e| format!("capes/{name}.png: {e}"))?;
    cape::decode(&bytes)
}

fn save_cape(safe: &SafePath, paths: &LauncherPaths, name: &str, image: &SkinImage) -> Result<(), String> {
    safe.create_dir_all(&paths.capes_dir()).map_err(|e| e.to_string())?;
    safe.write(&cape_path(paths, name), &image.encode_png()).map_err(|e| e.to_string())
}

fn unique_cape_name(library: &[CapeEntry], base: &str) -> String {
    let taken = |n: &str| library.iter().any(|e| e.name.eq_ignore_ascii_case(n));
    let base = base.trim();
    let base = if base.is_empty() { "Cape" } else { base };
    if !taken(base) {
        return base.to_string();
    }
    (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).expect("some free name")
}

// ---------------------------------------------------------------- actions

impl McApp {
    /// Switch the editor between skins and capes.
    pub fn set_skin_mode(&mut self, mode: Mode) {
        let st = &mut self.skins_ui;
        if st.mode == mode {
            return;
        }
        std::mem::swap(&mut st.camera, &mut st.cape.camera);
        st.last_drawn.clear();
        st.stroke = false;
        st.rotating = false;
        st.mode = mode;
        if mode == Mode::Cape {
            if st.tool == Tool::Eraser {
                st.tool = Tool::Pencil;
            }
            if !st.cape.loaded {
                self.reload_capes();
            }
            if self.skins_ui.cape.editing.is_none() {
                match self.skins_ui.cape.library.first().map(|e| e.name.clone()) {
                    Some(n) => self.open_cape(&n),
                    None => {
                        let (name, img) = cape::templates().remove(0);
                        self.new_cape(name.to_string(), img);
                    }
                }
            }
        }
    }

    pub fn reload_capes(&mut self) {
        let (lib, errors) = load_library(&self.services().paths);
        self.skins_ui.cape.library = lib;
        self.skins_ui.cape.loaded = true;
        for e in errors {
            self.toast(ToastKind::Error, e);
        }
    }

    pub(super) fn open_cape(&mut self, name: &str) {
        let Some(e) = self.skins_ui.cape.library.iter().find(|e| e.name == name) else {
            return;
        };
        self.skins_ui.cape.editing = Some(Editing::new(e.name.clone(), e.image.clone(), ArmModel::Classic, true));
    }

    /// Start a new, unsaved cape.
    pub(super) fn new_cape(&mut self, base: String, image: SkinImage) {
        let name = unique_cape_name(&self.skins_ui.cape.library, &base);
        self.skins_ui.cape.editing = Some(Editing::new(name, image, ArmModel::Classic, false));
    }

    pub(super) fn save_current_cape(&mut self, allow_overwrite: bool) {
        let Some(ed) = &self.skins_ui.cape.editing else { return };
        let name = ed.name.trim().to_string();
        if let Err(e) = valid_name(&name) {
            self.toast(ToastKind::Error, e.replace("skin", "cape").replace("Skin", "Cape"));
            return;
        }
        let same = ed.saved_name.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&name));
        let exists = self.skins_ui.cape.library.iter().any(|e| e.name.eq_ignore_ascii_case(&name));
        if exists && !same && !allow_overwrite {
            self.skins_ui.pending = Some(Pending::OverwriteCape);
            return;
        }
        let image = ed.image.clone();
        let svc = self.services().clone();
        match save_cape(&svc.safe, &svc.paths, &name, &image) {
            Ok(()) => {
                if let Some(ed) = &mut self.skins_ui.cape.editing {
                    ed.name = name.clone();
                    ed.saved_name = Some(name.clone());
                    ed.dirty = false;
                }
                let lib = &mut self.skins_ui.cape.library;
                match lib.iter_mut().find(|e| e.name.eq_ignore_ascii_case(&name)) {
                    Some(e) => {
                        e.name = name.clone();
                        e.image = image;
                    }
                    None => {
                        lib.push(CapeEntry { name: name.clone(), image });
                        lib.sort_by_key(|e| e.name.to_lowercase());
                    }
                }
                self.toast(ToastKind::Success, format!("Saved capes/{name}.png"));
            }
            Err(e) => self.toast(ToastKind::Error, format!("Could not save the cape: {e}")),
        }
    }

    pub(super) fn delete_cape(&mut self, name: &str) {
        let svc = self.services().clone();
        match svc.safe.trash_file(&cape_path(&svc.paths, name)) {
            Ok(()) => {
                self.skins_ui.cape.library.retain(|e| e.name != name);
                if let Some(ed) = &mut self.skins_ui.cape.editing {
                    if ed.saved_name.as_deref() == Some(name) {
                        ed.saved_name = None;
                        ed.dirty = true;
                    }
                }
                if self.config.play_cape == name {
                    self.config.play_cape.clear();
                    self.save_config();
                }
                self.toast(ToastKind::Success, format!("{name} moved to the recycle bin"));
            }
            Err(e) => self.toast(ToastKind::Error, format!("Could not delete {name}: {e}")),
        }
    }

    /// Import cape PNGs (64×32, or old 22×17) into `capes/`.
    pub fn import_cape_files(&mut self, files: Vec<PathBuf>) {
        if !self.skins_ui.cape.loaded {
            self.reload_capes();
        }
        let svc = self.services().clone();
        let mut last = None;
        for f in files {
            let label = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let res = std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| cape::decode(&b));
            match res {
                Ok(image) => {
                    let stem = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    let name = unique_cape_name(&self.skins_ui.cape.library, &stem);
                    if let Err(e) = valid_name(&name) {
                        self.toast(ToastKind::Error, format!("{label}: {e}"));
                        continue;
                    }
                    match save_cape(&svc.safe, &svc.paths, &name, &image) {
                        Ok(()) => {
                            self.skins_ui.cape.library.push(CapeEntry { name: name.clone(), image });
                            self.toast(ToastKind::Success, format!("Imported {label} as cape \"{name}\""));
                            last = Some(name);
                        }
                        Err(e) => self.toast(ToastKind::Error, format!("{label}: {e}")),
                    }
                }
                Err(e) => self.toast(ToastKind::Error, format!("{label}: {e}")),
            }
        }
        self.skins_ui.cape.library.sort_by_key(|e| e.name.to_lowercase());
        if let Some(name) = last {
            if !self.skins_ui.cape.editing.as_ref().is_some_and(|e| e.dirty) {
                self.open_cape(&name);
            }
        }
    }

    fn pick_cape_files(&mut self) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Import capes")
            .add_filter("Capes (64×32 PNG)", &["png"])
            .pick_files();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            if let Some(files) = dialog.await {
                let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
                b.apply(move |app| app.import_cape_files(paths));
            }
        });
    }

    fn export_cape(&mut self) {
        let Some(ed) = &self.skins_ui.cape.editing else { return };
        let bytes = ed.image.encode_png();
        let name = if ed.name.trim().is_empty() { "cape".to_string() } else { ed.name.trim().to_string() };
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Export cape")
            .set_file_name(format!("{name}.png"))
            .add_filter("PNG", &["png"])
            .save_file();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            if let Some(file) = dialog.await {
                let path = file.path().to_path_buf();
                let res = tokio::fs::write(&path, bytes).await;
                b.apply(move |app| match res {
                    Ok(()) => app.toast(ToastKind::Success, format!("Exported {}", path.display())),
                    Err(e) => app.toast(ToastKind::Error, format!("Export failed: {e}")),
                });
            }
        });
    }

    /// The skin the cape is previewed on: the one open in skin mode, else
    /// the Play skin, else the starter character.
    pub(super) fn cape_preview_skin(&mut self) -> (SkinImage, ArmModel) {
        if let Some(ed) = &self.skins_ui.editing {
            return (ed.image.clone(), ed.arms);
        }
        if !self.skins_ui.loaded {
            self.reload_skins();
        }
        let play = &self.config.play_skin;
        self.skins_ui
            .library
            .iter()
            .find(|e| &e.name == play)
            .or(self.skins_ui.library.first())
            .map(|e| (e.image.clone(), e.arms))
            .unwrap_or_else(|| (skin::starter(false, ArmModel::Classic), ArmModel::Classic))
    }

    fn ask_new_cape(&mut self, base: String, image: SkinImage) {
        if self.skins_ui.cape.editing.as_ref().is_some_and(|e| e.dirty) {
            self.skins_ui.pending = Some(Pending::Discard(Box::new(AfterDiscard::NewCape(base, image))));
        } else {
            self.new_cape(base, image);
        }
    }
}

// --------------------------------------------------------------------- UI

fn cape_thumb_camera() -> Camera {
    Camera {
        yaw: std::f32::consts::PI - 0.35,
        pitch: 0.1,
        distance: 32.0,
        target_y: 16.0,
    }
}

/// Left column in cape mode: new / import / templates and saved capes.
pub fn library_panel(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    ui.horizontal(|ui| {
        if widgets::accent_button(ui, &pal, "+ New").on_hover_text("Start from a template or a blank cape").clicked() {
            app.skins_ui.cape.templates_open = true;
        }
        if ui.button("+ Import…").on_hover_text("Import 64×32 cape PNGs (or drop them on the window)").clicked() {
            app.pick_cape_files();
        }
    });
    if ui
        .add_sized([ui.available_width(), 28.0], egui::Button::new("✨ Templates"))
        .on_hover_text("Ten ready-made capes to use or edit")
        .clicked()
    {
        app.skins_ui.cape.templates_open = true;
    }
    ui.add_space(6.0);
    if app.skins_ui.cape.library.is_empty() {
        ui.label(widgets::dim("No saved capes yet. Pick a template, paint it and press Save.", &pal));
        return;
    }
    let current = app.skins_ui.cape.editing.as_ref().and_then(|e| e.saved_name.clone());
    let playing = app.config.play_cape.clone();
    let model = app.skins_ui.cape.model.clone();
    let cam = cape_thumb_camera();
    let mut open = None;
    egui::ScrollArea::vertical()
        .id_salt("capes_library")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for entry in &app.skins_ui.cape.library {
                let selected = current.as_deref() == Some(entry.name.as_str());
                let resp = widgets::clickable_area(ui, egui::vec2(ui.available_width(), 52.0), |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), Sense::hover());
                        skin::render(ui.painter(), rect, &model, &entry.image, &cam, &RenderOptions::default());
                        ui.vertical(|ui| {
                            ui.add_space(6.0);
                            let t = RichText::new(&entry.name).strong();
                            ui.add(egui::Label::new(if selected { t.color(pal.accent) } else { t }).truncate());
                            let note = if playing == entry.name { "on elytra in game" } else { "64×32" };
                            ui.label(widgets::dim(note, &pal));
                        });
                    });
                });
                if selected {
                    ui.painter().rect_stroke(resp.rect, 6.0, egui::Stroke::new(1.5_f32, pal.accent), egui::StrokeKind::Inside);
                }
                if resp.clicked() && !selected {
                    open = Some(entry.name.clone());
                }
                resp.context_menu(|ui| {
                    if ui.button("🗑 Delete…").clicked() {
                        app.skins_ui.pending = Some(Pending::DeleteCape(entry.name.clone()));
                        ui.close_menu();
                    }
                });
            }
        });
    if let Some(name) = open {
        if app.skins_ui.cape.editing.as_ref().is_some_and(|e| e.dirty) {
            app.skins_ui.pending = Some(Pending::Discard(Box::new(AfterDiscard::OpenCape(name))));
        } else {
            app.open_cape(&name);
        }
    }
}

/// The ten designs (and a blank cape) to start from.
pub fn templates_window(app: &mut McApp, ctx: &egui::Context) {
    if !app.skins_ui.cape.templates_open {
        return;
    }
    let pal = app.pal;
    let mut open = true;
    let mut chosen: Option<(String, SkinImage)> = None;
    let model = app.skins_ui.cape.model.clone();
    let cam = cape_thumb_camera();
    let mut list: Vec<(String, SkinImage)> =
        cape::templates().into_iter().map(|(n, i)| (n.to_string(), i)).collect();
    list.push(("Blank cape".into(), cape::blank()));
    egui::Window::new("✨ Cape templates")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(widgets::dim("Click one to start a new cape from it. You can paint over every pixel.", &pal));
            ui.add_space(6.0);
            egui::Grid::new("cape_templates").num_columns(6).spacing([10.0, 10.0]).show(ui, |ui| {
                for (i, (name, img)) in list.iter().enumerate() {
                    let resp = widgets::clickable_area(ui, egui::vec2(96.0, 124.0), |ui| {
                        ui.vertical_centered(|ui| {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(90.0, 100.0), Sense::hover());
                            skin::render(ui.painter(), rect, &model, img, &cam, &RenderOptions::default());
                            ui.label(RichText::new(name).small());
                        });
                    });
                    if resp.on_hover_text(format!("New cape from \"{name}\"")).clicked() {
                        chosen = Some((name.clone(), img.clone()));
                    }
                    if i % 6 == 5 {
                        ui.end_row();
                    }
                }
            });
        });
    if let Some((name, img)) = chosen {
        app.skins_ui.cape.templates_open = false;
        let base = if name == "Blank cape" { "My cape".to_string() } else { name };
        app.ask_new_cape(base, img);
    } else if !open {
        app.skins_ui.cape.templates_open = false;
    }
}

/// Right column in cape mode.
pub fn tools_panel(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut save = false;
    let mut export = false;
    let mut wear: Option<String> = None;
    let playing = app.config.play_cape.clone();
    let st = &mut app.skins_ui;
    let Some(ed) = st.cape.editing.as_mut() else { return };

    widgets::card(ui, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").strong());
            if ed.dirty {
                ui.label(RichText::new("• unsaved").color(pal.warn));
            }
        });
        ui.add(egui::TextEdit::singleline(&mut ed.name).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if widgets::accent_button(ui, &pal, "✔ Save").on_hover_text("Save to capes/ (Ctrl+S). Change the name first to save a copy.").clicked() {
                save = true;
            }
            if ui.button("⬆ Export…").on_hover_text("Save a copy of the PNG anywhere").clicked() {
                export = true;
            }
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(!ed.undo.is_empty(), egui::Button::new("⟲ Undo")).clicked() {
                ed.undo();
            }
            if ui.add_enabled(!ed.redo.is_empty(), egui::Button::new("⟳ Redo")).clicked() {
                ed.redo();
            }
        });
    });
    ui.add_space(8.0);

    widgets::card(ui, &pal, |ui| {
        ui.label(RichText::new("In game").strong());
        match &ed.saved_name {
            Some(saved) if playing == *saved => {
                ui.label(RichText::new("✔ Your elytra wears this cape").color(pal.accent));
                if ui.button("Use the normal elytra").clicked() {
                    wear = Some(String::new());
                }
            }
            Some(saved) => {
                if ui.button("🚩 Wear on elytra in game").clicked() {
                    wear = Some(saved.clone());
                }
            }
            None => {
                ui.label(widgets::dim("Save the cape first to use it in game.", &pal));
            }
        }
        ui.label(widgets::dim(
            "Offline Minecraft shows no capes, so mclaunch gives your elytra (1.9+) this cape's design, with the same resource pack as your skin. Only you see it.",
            &pal,
        ));
    });
    ui.add_space(8.0);

    widgets::card(ui, &pal, |ui| {
        ui.label(RichText::new("Tools").strong());
        egui::Grid::new("cape_tools").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
            let tools: Vec<Tool> = Tool::ALL.into_iter().filter(|t| *t != Tool::Eraser).collect();
            for (i, t) in tools.iter().enumerate() {
                if ui
                    .add_sized([105.0, 26.0], egui::SelectableLabel::new(st.tool == *t, t.label()))
                    .on_hover_text(t.hint())
                    .clicked()
                {
                    st.tool = *t;
                }
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Brush");
            for b in 1..=3 {
                ui.selectable_value(&mut st.brush, b, format!("{0}×{0}", 2 * b - 1));
            }
        });
        ui.checkbox(&mut st.mirror, "Mirror left ↔ right");
        if ui
            .button("Match edges & elytra to the design")
            .on_hover_text("Colours the cape's edges and inside, and the elytra part of the texture, from the outside design")
            .clicked()
        {
            ed.checkpoint();
            cape::finish_edges(&mut ed.image);
            cape::fill_elytra(&mut ed.image);
            ed.dirty = true;
        }
    });
    ui.add_space(8.0);

    colour_card(ui, &pal, st);
    ui.add_space(8.0);

    pose_card(ui, &pal, st);
    ui.add_space(8.0);

    widgets::card(ui, &pal, |ui| {
        ui.label(RichText::new("View").strong());
        ui.horizontal(|ui| {
            ui.label("Wear as");
            ui.selectable_value(&mut st.cape.elytra, false, "🚩 Cape");
            ui.selectable_value(&mut st.cape.elytra, true, "🕊 Elytra")
                .on_hover_text("The elytra uses the cape's texture (its right half). You can paint it here too.");
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut st.cape.show_player, "Show player");
            ui.checkbox(&mut st.grid, "Grid");
        });
        ui.label(widgets::dim("The player is the skin open in Skin mode (or your Play skin).", &pal));
    });

    if save {
        app.save_current_cape(false);
    }
    if export {
        app.export_cape();
    }
    if let Some(name) = wear {
        let msg = if name.is_empty() {
            "The elytra looks normal again".to_string()
        } else {
            format!("Your elytra will wear \"{name}\" when you press Play")
        };
        app.config.play_cape = name;
        app.save_config();
        app.toast(ToastKind::Success, msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_and_names() {
        let d = tempfile::tempdir().unwrap();
        let safe = SafePath::new(d.path()).unwrap();
        let paths = LauncherPaths::new(safe.root());
        let (name, img) = cape::templates().remove(4);
        save_cape(&safe, &paths, name, &img).unwrap();
        std::fs::write(paths.capes_dir().join("junk.png"), b"nope").unwrap();
        let (lib, errors) = load_library(&paths);
        assert_eq!(lib.len(), 1);
        assert_eq!(lib[0].name, name);
        assert_eq!(lib[0].image, img);
        assert_eq!(errors.len(), 1);
        assert_eq!(load_cape(&paths, name).unwrap(), img);
        assert_eq!(unique_cape_name(&lib, name), format!("{name} 2"));
        assert_eq!(unique_cape_name(&lib, "Other"), "Other");
    }
}
