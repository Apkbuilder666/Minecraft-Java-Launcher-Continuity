//! Skins: a 3D skin editor. You paint straight onto the rotating player
//! model, and skins are saved as standard PNGs in `skins/` (64×64, or
//! legacy 64×32).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Align, Color32, Layout, PointerButton, Pos2, RichText, Sense, Ui};
use mclaunch_core::LauncherPaths;
use mclaunch_safety::SafePath;
use serde::{Deserialize, Serialize};

use crate::app::{McApp, ToastKind};
use crate::skin::{self, ArmModel, BodyPart, Camera, Drawn, Layer, Model, RenderOptions, SkinImage};
use crate::views::settings::open_path;
use crate::widgets;

const MAX_UNDO: usize = 200;

pub mod capes;

/// What the editor works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Skin,
    Cape,
}

/// The open document of the current mode (skin or cape), as `Option<&mut Editing>`.
macro_rules! doc_mut {
    ($st:expr) => {
        match $st.mode {
            Mode::Skin => $st.editing.as_mut(),
            Mode::Cape => $st.cape.editing.as_mut(),
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Pencil,
    Eraser,
    Fill,
    Picker,
    Darken,
    Lighten,
}

impl Tool {
    const ALL: [Tool; 6] = [
        Tool::Pencil,
        Tool::Eraser,
        Tool::Fill,
        Tool::Picker,
        Tool::Darken,
        Tool::Lighten,
    ];

    fn label(self) -> &'static str {
        match self {
            Tool::Pencil => "✏ Pencil",
            Tool::Eraser => "✖ Eraser",
            Tool::Fill => "■ Fill",
            Tool::Picker => "✚ Pick",
            Tool::Darken => "🔽 Darken",
            Tool::Lighten => "🔼 Lighten",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Tool::Pencil => "Paint pixels (B)",
            Tool::Eraser => "Clear overlay pixels. The base layer is always solid in game (E)",
            Tool::Fill => "Fill the same-coloured area of one face (G)",
            Tool::Picker => "Take the colour of a pixel (I, or Alt+click with any tool)",
            Tool::Darken => "Darken pixels a little per stroke",
            Tool::Lighten => "Lighten pixels a little per stroke",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintLayer {
    /// Whatever is visible under the cursor.
    Auto,
    Base,
    Overlay,
}

pub struct SkinEntry {
    pub name: String,
    pub image: SkinImage,
    pub arms: ArmModel,
}

pub struct Editing {
    /// Name it was loaded from / last saved as.
    pub saved_name: Option<String>,
    pub name: String,
    pub image: SkinImage,
    pub arms: ArmModel,
    undo: Vec<SkinImage>,
    redo: Vec<SkinImage>,
    pub dirty: bool,
}

impl Editing {
    fn new(name: String, image: SkinImage, arms: ArmModel, saved: bool) -> Self {
        Self {
            saved_name: saved.then(|| name.clone()),
            name,
            image,
            arms,
            undo: Vec::new(),
            redo: Vec::new(),
            dirty: !saved,
        }
    }

    fn checkpoint(&mut self) {
        self.undo.push(self.image.clone());
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.image, prev));
            self.dirty = true;
        }
    }

    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.image, next));
            self.dirty = true;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Starter,
    Blank,
    CopyCurrent,
}

pub struct NewDialog {
    name: String,
    legacy: bool,
    arms: ArmModel,
    template: Template,
}

enum Pending {
    /// Discard unsaved changes, then do this.
    Discard(Box<AfterDiscard>),
    Overwrite,
    Delete(String),
    ToLegacy,
    OverwriteCape,
    DeleteCape(String),
}

enum AfterDiscard {
    Open(String),
    New,
    OpenCape(String),
    NewCape(String, SkinImage),
}

pub struct SkinsUi {
    pub mode: Mode,
    /// Preview animation, its clock and whether it is paused.
    pub pose: skin::Pose,
    pose_time: f32,
    pose_paused: bool,
    pub cape: capes::CapeState,
    loaded: bool,
    pub library: Vec<SkinEntry>,
    models: HashMap<(bool, ArmModel), Arc<Model>>,
    pub editing: Option<Editing>,
    tool: Tool,
    color: [u8; 4],
    recent: Vec<[u8; 4]>,
    brush: usize,
    mirror: bool,
    paint_layer: PaintLayer,
    show_base: bool,
    show_overlay: bool,
    parts: [bool; 6],
    spread: f32,
    grid: bool,
    camera: Camera,
    last_drawn: Vec<Drawn>,
    stroke: bool,
    rotating: bool,
    last_pointer: Option<Pos2>,
    stroke_done: HashSet<(usize, usize)>,
    new_dialog: Option<NewDialog>,
    pending: Option<Pending>,
    /// Characters gallery
    gallery_open: bool,
    gallery_group: Option<crate::characters::Group>,
    gallery_category: Option<String>,
    gallery_selected: Option<usize>,
}

impl Default for SkinsUi {
    fn default() -> Self {
        Self {
            // developer aid (screenshots): MCLAUNCH_POSE=walk|run|wave|sit
            pose: match std::env::var("MCLAUNCH_POSE").as_deref() {
                Ok("walk") => skin::Pose::Walk,
                Ok("run") => skin::Pose::Run,
                Ok("wave") => skin::Pose::Wave,
                Ok("sit") => skin::Pose::Sit,
                _ => skin::Pose::Still,
            },
            pose_time: 0.35,
            pose_paused: false,
            mode: Mode::Skin,
            cape: Default::default(),
            loaded: false,
            library: Vec::new(),
            models: HashMap::new(),
            editing: None,
            tool: Tool::Pencil,
            color: [52, 120, 196, 255],
            recent: Vec::new(),
            brush: 1,
            mirror: false,
            paint_layer: PaintLayer::Auto,
            show_base: true,
            show_overlay: true,
            parts: [true; 6],
            spread: 0.0,
            grid: false,
            camera: Camera::default(),
            last_drawn: Vec::new(),
            stroke: false,
            rotating: false,
            last_pointer: None,
            stroke_done: HashSet::new(),
            new_dialog: None,
            pending: None,
            // developer aid (screenshots): open the gallery at startup
            gallery_open: std::env::var_os("MCLAUNCH_CHARACTERS").is_some(),
            gallery_group: None,
            gallery_category: None,
            gallery_selected: std::env::var_os("MCLAUNCH_CHARACTERS").map(|_| 0),
        }
    }
}

impl SkinsUi {
    fn model(&mut self, legacy: bool, arms: ArmModel) -> Arc<Model> {
        // legacy skins are always classic
        let arms = if legacy { ArmModel::Classic } else { arms };
        self.models
            .entry((legacy, arms))
            .or_insert_with(|| Arc::new(Model::new(legacy, arms)))
            .clone()
    }

    fn remember_color(&mut self, c: [u8; 4]) {
        self.recent.retain(|r| *r != c);
        self.recent.insert(0, c);
        self.recent.truncate(16);
    }
}

// ---------------------------------------------------------------- storage

#[derive(Debug, Default, Serialize, Deserialize)]
struct SkinsIndex {
    #[serde(default)]
    models: BTreeMap<String, ArmModel>,
}

fn index_path(paths: &LauncherPaths) -> PathBuf {
    paths.skins_dir().join("skins.json")
}

fn load_index(paths: &LauncherPaths) -> SkinsIndex {
    std::fs::read(index_path(paths))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_index(safe: &SafePath, paths: &LauncherPaths, index: &SkinsIndex) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(index).map_err(|e| e.to_string())?;
    safe.write(&index_path(paths), &bytes).map_err(|e| e.to_string())
}

/// Load every `skins/*.png`. Files that are not skins are reported.
pub fn load_library(paths: &LauncherPaths) -> (Vec<SkinEntry>, Vec<String>) {
    let index = load_index(paths);
    let mut out = Vec::new();
    let mut errors = Vec::new();
    let Ok(rd) = std::fs::read_dir(paths.skins_dir()) else {
        return (out, errors);
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
        .collect();
    files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    for path in files {
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|b| SkinImage::decode_png(&b))
        {
            Ok(image) => {
                let arms = index
                    .models
                    .get(&name)
                    .copied()
                    .unwrap_or_else(|| guess_arms(&image));
                out.push(SkinEntry { name, image, arms });
            }
            Err(e) => errors.push(format!("{name}.png: {e}")),
        }
    }
    (out, errors)
}

/// One saved skin by name.
pub fn load_skin(paths: &LauncherPaths, name: &str) -> Result<(SkinImage, ArmModel), String> {
    let path = paths.skins_dir().join(format!("{name}.png"));
    let bytes = std::fs::read(&path).map_err(|e| format!("skins/{name}.png: {e}"))?;
    let image = SkinImage::decode_png(&bytes)?;
    let arms = load_index(paths)
        .models
        .get(name)
        .copied()
        .unwrap_or_else(|| guess_arms(&image));
    Ok((image, arms))
}

/// Slim skins leave the outer column of the classic right-arm area empty.
pub fn guess_arms(img: &SkinImage) -> ArmModel {
    if img.is_legacy() {
        return ArmModel::Classic;
    }
    let empty = (20..32).all(|v| img.get(54, v)[3] == 0 && img.get(55, v)[3] == 0);
    if empty {
        ArmModel::Slim
    } else {
        ArmModel::Classic
    }
}

fn save_skin(
    safe: &SafePath,
    paths: &LauncherPaths,
    name: &str,
    image: &SkinImage,
    arms: ArmModel,
) -> Result<(), String> {
    let path = paths.skins_dir().join(format!("{name}.png"));
    safe.create_dir_all(&paths.skins_dir()).map_err(|e| e.to_string())?;
    safe.write(&path, &image.encode_png()).map_err(|e| e.to_string())?;
    let mut index = load_index(paths);
    index.models.insert(name.to_string(), arms);
    save_index(safe, paths, &index)
}

fn valid_name(name: &str) -> Result<(), String> {
    let n = name.trim();
    if n.is_empty() {
        return Err("Give the skin a name".into());
    }
    if n.len() > 48 {
        return Err("Skin names can be at most 48 characters".into());
    }
    if !mclaunch_safety::is_plain_name(n)
        || n.starts_with('.')
        || n.contains(['*', '?', '"', '<', '>', '|'])
    {
        return Err("Skin names can't contain / \\ : * ? \" < > | or start with a dot".into());
    }
    Ok(())
}

fn unique_name(library: &[SkinEntry], base: &str) -> String {
    let base: String = base
        .chars()
        .map(|c| if c.is_alphanumeric() || " _-()".contains(c) { c } else { '_' })
        .collect();
    let base = base.trim();
    let base = if base.is_empty() { "Skin" } else { base };
    let taken = |n: &str| library.iter().any(|e| e.name.eq_ignore_ascii_case(n));
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base} {i}"))
        .find(|n| !taken(n))
        .expect("some free name")
}

// ---------------------------------------------------------------- actions

impl McApp {
    /// Names of the saved skins (loads the library the first time).
    pub fn skin_names(&mut self) -> Vec<String> {
        if !self.skins_ui.loaded {
            self.reload_skins();
        }
        self.skins_ui.library.iter().map(|e| e.name.clone()).collect()
    }

    pub fn reload_skins(&mut self) {
        let (lib, errors) = load_library(&self.services().paths);
        self.skins_ui.library = lib;
        self.skins_ui.loaded = true;
        for e in errors {
            self.toast(ToastKind::Error, e);
        }
    }

    fn open_skin(&mut self, name: &str) {
        let Some(e) = self.skins_ui.library.iter().find(|e| e.name == name) else {
            return;
        };
        self.skins_ui.editing = Some(Editing::new(e.name.clone(), e.image.clone(), e.arms, true));
    }

    fn save_current_skin(&mut self, allow_overwrite: bool) {
        let Some(ed) = &self.skins_ui.editing else {
            return;
        };
        let name = ed.name.trim().to_string();
        if let Err(e) = valid_name(&name) {
            self.toast(ToastKind::Error, e);
            return;
        }
        let same_as_loaded = ed
            .saved_name
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(&name));
        let exists = self
            .skins_ui
            .library
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case(&name));
        if exists && !same_as_loaded && !allow_overwrite {
            self.skins_ui.pending = Some(Pending::Overwrite);
            return;
        }
        let (image, arms) = (ed.image.clone(), ed.arms);
        let svc = self.services().clone();
        match save_skin(&svc.safe, &svc.paths, &name, &image, arms) {
            Ok(()) => {
                if let Some(ed) = &mut self.skins_ui.editing {
                    ed.name = name.clone();
                    ed.saved_name = Some(name.clone());
                    ed.dirty = false;
                }
                let lib = &mut self.skins_ui.library;
                match lib.iter_mut().find(|e| e.name.eq_ignore_ascii_case(&name)) {
                    Some(e) => {
                        e.name = name.clone();
                        e.image = image;
                        e.arms = arms;
                    }
                    None => {
                        lib.push(SkinEntry { name: name.clone(), image, arms });
                        lib.sort_by_key(|e| e.name.to_lowercase());
                    }
                }
                self.toast(ToastKind::Success, format!("Saved skins/{name}.png"));
            }
            Err(e) => self.toast(ToastKind::Error, format!("Could not save the skin: {e}")),
        }
    }

    fn delete_skin(&mut self, name: &str) {
        let svc = self.services().clone();
        let path = svc.paths.skins_dir().join(format!("{name}.png"));
        match svc.safe.trash_file(&path) {
            Ok(()) => {
                let mut index = load_index(&svc.paths);
                if index.models.remove(name).is_some() {
                    let _ = save_index(&svc.safe, &svc.paths, &index);
                }
                self.skins_ui.library.retain(|e| e.name != name);
                if let Some(ed) = &mut self.skins_ui.editing {
                    if ed.saved_name.as_deref() == Some(name) {
                        ed.saved_name = None;
                        ed.dirty = true;
                    }
                }
                self.toast(ToastKind::Success, format!("{name} moved to the recycle bin"));
            }
            Err(e) => self.toast(ToastKind::Error, format!("Could not delete {name}: {e}")),
        }
    }

    /// Import PNG skins (file picker or dropped on the window) into `skins/`.
    pub fn import_skin_files(&mut self, files: Vec<PathBuf>) {
        if !self.skins_ui.loaded {
            self.reload_skins();
        }
        let svc = self.services().clone();
        let mut last = None;
        for f in files {
            let label = f
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if label.to_ascii_lowercase().ends_with(".zip") {
                // a skin pack: every skin PNG inside
                let res = std::fs::read(&f).map_err(|e| e.to_string()).and_then(|b| crate::characters::read_zip(&b));
                match res {
                    Ok((skins, errors)) => {
                        let mut added = 0;
                        for c in skins {
                            match self.add_to_library(&c.name, c.image, c.arms) {
                                Ok(n) => {
                                    added += 1;
                                    last = Some(n);
                                }
                                Err(e) => self.toast(ToastKind::Error, format!("{}: {e}", c.name)),
                            }
                        }
                        if added == 0 {
                            self.toast(ToastKind::Error, format!("{label}: no 64×64 or 64×32 skin PNGs inside"));
                        } else {
                            self.toast(ToastKind::Success, format!("Imported {added} skin(s) from {label}"));
                        }
                        if !errors.is_empty() {
                            self.toast(ToastKind::Error, format!("{label}: {} file(s) skipped ({})", errors.len(), errors[0]));
                        }
                    }
                    Err(e) => self.toast(ToastKind::Error, format!("{label}: {e}")),
                }
                continue;
            }
            let res = std::fs::read(&f)
                .map_err(|e| e.to_string())
                .and_then(|b| SkinImage::decode_png(&b));
            match res {
                Ok(image) => {
                    let stem = f
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let name = unique_name(&self.skins_ui.library, &stem);
                    let arms = guess_arms(&image);
                    match save_skin(&svc.safe, &svc.paths, &name, &image, arms) {
                        Ok(()) => {
                            let fmt = if image.is_legacy() { "64×32 legacy" } else { "64×64" };
                            self.skins_ui.library.push(SkinEntry { name: name.clone(), image, arms });
                            self.toast(ToastKind::Success, format!("Imported {label} as \"{name}\" ({fmt})"));
                            last = Some(name);
                        }
                        Err(e) => self.toast(ToastKind::Error, format!("{label}: {e}")),
                    }
                }
                Err(e) => self.toast(ToastKind::Error, format!("{label}: {e}")),
            }
        }
        self.skins_ui.library.sort_by_key(|e| e.name.to_lowercase());
        if let Some(name) = last {
            let dirty = self.skins_ui.editing.as_ref().is_some_and(|e| e.dirty);
            if !dirty {
                self.open_skin(&name);
            }
        }
    }

    /// Save a skin into the library under a free name based on `base`.
    pub fn add_to_library(&mut self, base: &str, image: SkinImage, arms: ArmModel) -> Result<String, String> {
        if !self.skins_ui.loaded {
            self.reload_skins();
        }
        let svc = self.services().clone();
        let name = unique_name(&self.skins_ui.library, base);
        save_skin(&svc.safe, &svc.paths, &name, &image, arms)?;
        self.skins_ui.library.push(SkinEntry { name: name.clone(), image, arms });
        self.skins_ui.library.sort_by_key(|e| e.name.to_lowercase());
        Ok(name)
    }

    fn pick_skin_files(&mut self) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Import skins")
            .add_filter("Skins (PNG or zip of PNGs)", &["png", "zip"])
            .pick_files();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            if let Some(files) = dialog.await {
                let paths: Vec<PathBuf> = files.iter().map(|f| f.path().to_path_buf()).collect();
                b.apply(move |app| app.import_skin_files(paths));
            }
        });
    }

    fn export_skin(&mut self) {
        let Some(ed) = &self.skins_ui.editing else {
            return;
        };
        let bytes = ed.image.encode_png();
        let name = if ed.name.trim().is_empty() { "skin".to_string() } else { ed.name.trim().to_string() };
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Export skin")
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
}

// --------------------------------------------------------------------- UI

pub fn show(app: &mut McApp, ui: &mut Ui) {
    if !app.skins_ui.loaded {
        app.reload_skins();
        if app.skins_ui.editing.is_none() {
            match app.skins_ui.library.first().map(|e| e.name.clone()) {
                Some(n) => app.open_skin(&n),
                None => {
                    let img = skin::starter(false, ArmModel::Classic);
                    app.skins_ui.editing =
                        Some(Editing::new("My skin".into(), img, ArmModel::Classic, false));
                }
            }
        }
    }
    // developer aid (screenshots): start in cape mode
    if app.skins_ui.mode == Mode::Skin && !app.skins_ui.cape.loaded && std::env::var_os("MCLAUNCH_SKIN_MODE").is_some_and(|m| m == "cape") {
        app.set_skin_mode(Mode::Cape);
    }
    shortcuts(app, ui);
    let pal = app.pal;

    ui.horizontal(|ui| {
        widgets::pixel_heading(ui, "Skins", 16.0);
        ui.add_space(8.0);
        let mut mode = app.skins_ui.mode;
        ui.selectable_value(&mut mode, Mode::Skin, "👤 Skin");
        ui.selectable_value(&mut mode, Mode::Cape, "🚩 Cape");
        if mode != app.skins_ui.mode {
            app.set_skin_mode(mode);
        }
        ui.label(widgets::dim(
            if app.skins_ui.mode == Mode::Cape { "3D cape editor" } else { "3D skin editor" },
            &pal,
        ));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let cape = app.skins_ui.mode == Mode::Cape;
            if ui.button(if cape { "📂 Open capes/ folder" } else { "📂 Open skins/ folder" }).clicked() {
                let dir = if cape { app.services().paths.capes_dir() } else { app.services().paths.skins_dir() };
                let _ = app.services().safe.create_dir_all(&dir);
                open_path(app, &dir);
            }
            if ui.button("⟳ Reload").clicked() {
                if cape {
                    app.reload_capes();
                } else {
                    app.reload_skins();
                }
            }
        });
    });
    ui.add_space(6.0);

    // three fixed columns: library | 3D view | tools
    let full = ui.available_rect_before_wrap();
    let gap = 12.0;
    let left_w = 200.0;
    let right_w = 260.0;
    let left = egui::Rect::from_min_size(full.min, egui::vec2(left_w, full.height()));
    let right = egui::Rect::from_min_max(
        egui::pos2(full.max.x - right_w, full.min.y),
        full.max,
    );
    let center = egui::Rect::from_min_max(
        egui::pos2(left.max.x + gap, full.min.y),
        egui::pos2(right.min.x - gap, full.max.y),
    );
    let mut child = |r: egui::Rect| ui.new_child(egui::UiBuilder::new().max_rect(r).layout(Layout::top_down(Align::Min)));
    let cape = app.skins_ui.mode == Mode::Cape;
    let mut lui = child(left);
    if cape {
        capes::library_panel(app, &mut lui);
    } else {
        library_panel(app, &mut lui);
    }
    let mut cui = child(center);
    viewport(app, &mut cui);
    let mut rui = child(right);
    egui::ScrollArea::vertical()
        .id_salt("skins_tools")
        .auto_shrink([false, false])
        .show(&mut rui, |ui| {
            if cape {
                capes::tools_panel(app, ui);
            } else {
                tools_panel(app, ui);
            }
        });
    ui.allocate_rect(full, Sense::hover());

    new_dialog(app, ui.ctx());
    pending_dialog(app, ui.ctx());
    gallery(app, ui.ctx());
    capes::templates_window(app, ui.ctx());
}

fn shortcuts(app: &mut McApp, ui: &mut Ui) {
    if ui.ctx().wants_keyboard_input() {
        return;
    }
    let (undo, redo, save, keys) = ui.input(|i| {
        let cmd = i.modifiers.command;
        let z = i.key_pressed(egui::Key::Z);
        (
            cmd && z && !i.modifiers.shift,
            cmd && (i.key_pressed(egui::Key::Y) || (z && i.modifiers.shift)),
            cmd && i.key_pressed(egui::Key::S),
            if cmd {
                None
            } else if i.key_pressed(egui::Key::B) {
                Some(Tool::Pencil)
            } else if i.key_pressed(egui::Key::E) {
                Some(Tool::Eraser)
            } else if i.key_pressed(egui::Key::G) {
                Some(Tool::Fill)
            } else if i.key_pressed(egui::Key::I) {
                Some(Tool::Picker)
            } else {
                None
            },
        )
    });
    if let Some(ed) = doc_mut!(app.skins_ui) {
        if undo {
            ed.undo();
        }
        if redo {
            ed.redo();
        }
    }
    if let Some(t) = keys {
        app.skins_ui.tool = t;
    }
    if save {
        match app.skins_ui.mode {
            Mode::Skin => app.save_current_skin(false),
            Mode::Cape => app.save_current_cape(false),
        }
    }
}

fn library_panel(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    ui.horizontal(|ui| {
        if widgets::accent_button(ui, &pal, "+ New").clicked() {
            if app.skins_ui.editing.as_ref().is_some_and(|e| e.dirty) {
                app.skins_ui.pending = Some(Pending::Discard(Box::new(AfterDiscard::New)));
            } else {
                open_new_dialog(app);
            }
        }
        if ui.button("+ Import…").on_hover_text("Import 64×64 or 64×32 PNG skins, or a zip of them (or drop them on the window)").clicked() {
            app.pick_skin_files();
        }
    });
    if ui
        .add_sized([ui.available_width(), 28.0], egui::Button::new("🎭 Characters"))
        .on_hover_text("Ready-made characters to use or edit")
        .clicked()
    {
        app.skins_ui.gallery_open = true;
    }
    ui.add_space(6.0);
    if app.skins_ui.library.is_empty() {
        ui.label(widgets::dim("No saved skins yet. Paint one and press Save.", &pal));
        return;
    }
    let current = app.skins_ui.editing.as_ref().and_then(|e| e.saved_name.clone());
    let mut open = None;
    let thumb_cam = Camera {
        yaw: 0.6,
        pitch: 0.3,
        distance: 30.0,
        target_y: 28.0,
    };
    let thumb_opts = RenderOptions {
        parts: [true, false, false, false, false, false],
        ..Default::default()
    };
    // models for the thumbnails
    let entries: Vec<(String, bool, ArmModel)> = app
        .skins_ui
        .library
        .iter()
        .map(|e| (e.name.clone(), e.image.is_legacy(), e.arms))
        .collect();
    let models: Vec<Arc<Model>> = entries
        .iter()
        .map(|(_, l, a)| app.skins_ui.model(*l, *a))
        .collect();
    egui::ScrollArea::vertical()
        .id_salt("skins_library")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, entry) in app.skins_ui.library.iter().enumerate() {
                let selected = current.as_deref() == Some(entry.name.as_str());
                let resp = widgets::clickable_area(ui, egui::vec2(ui.available_width(), 52.0), |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), Sense::hover());
                        skin::render(
                            ui.painter(),
                            rect,
                            &models[i],
                            &entry.image,
                            &thumb_cam,
                            &thumb_opts,
                        );
                        ui.vertical(|ui| {
                            ui.add_space(6.0);
                            let t = RichText::new(&entry.name).strong();
                            ui.add(egui::Label::new(if selected { t.color(pal.accent) } else { t }).truncate());
                            let fmt = if entry.image.is_legacy() {
                                "64×32 legacy".to_string()
                            } else {
                                format!(
                                    "64×64 · {}",
                                    if entry.arms == ArmModel::Slim { "slim" } else { "classic" }
                                )
                            };
                            ui.label(widgets::dim(fmt, &pal));
                        });
                    });
                });
                if selected {
                    ui.painter().rect_stroke(
                        resp.rect,
                        6.0,
                        egui::Stroke::new(1.5_f32, pal.accent),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() && !selected {
                    open = Some(entry.name.clone());
                }
                resp.context_menu(|ui| {
                    if ui.button("🗑 Delete…").clicked() {
                        app.skins_ui.pending = Some(Pending::Delete(entry.name.clone()));
                        ui.close_menu();
                    }
                });
            }
        });
    if let Some(name) = open {
        if app.skins_ui.editing.as_ref().is_some_and(|e| e.dirty) {
            app.skins_ui.pending = Some(Pending::Discard(Box::new(AfterDiscard::Open(name))));
        } else {
            app.open_skin(&name);
        }
    }
}

fn open_new_dialog(app: &mut McApp) {
    let name = unique_name(&app.skins_ui.library, "New skin");
    app.skins_ui.new_dialog = Some(NewDialog {
        name,
        legacy: false,
        arms: ArmModel::Classic,
        template: Template::Starter,
    });
}

/// Pixels a tool touches around a hit (brush size), within the same face.
fn brush_texels(q: &skin::Quad, brush: usize) -> Vec<(usize, usize)> {
    let r = brush.saturating_sub(1) as isize;
    let mut out = Vec::new();
    for dv in -r..=r {
        for du in -r..=r {
            let u = q.u as isize + du;
            let v = q.v as isize + dv;
            if u >= 0 && v >= 0 && q.face.contains(u as usize, v as usize) {
                out.push((u as usize, v as usize));
            }
        }
    }
    out
}

fn flood_fill(img: &mut SkinImage, face: skin::FaceRect, u: usize, v: usize, color: [u8; 4]) {
    let target = img.get(u, v);
    if target == color {
        return;
    }
    let mut stack = vec![(u, v)];
    while let Some((x, y)) = stack.pop() {
        if !face.contains(x, y) || img.get(x, y) != target {
            continue;
        }
        img.set(x, y, color);
        if x > 0 {
            stack.push((x - 1, y));
        }
        if y > 0 {
            stack.push((x, y - 1));
        }
        stack.push((x + 1, y));
        stack.push((x, y + 1));
    }
}

/// Apply the current tool to one model pixel (and its mirror).
fn apply_tool(ui_state: &mut SkinsUi, model: &Model, qi: usize, alt: bool) {
    let tool = if alt { Tool::Picker } else { ui_state.tool };
    let Some(ed) = doc_mut!(ui_state) else {
        return;
    };
    let q = model.quads[qi];
    if tool == Tool::Picker {
        let mut c = ed.image.get(q.u, q.v);
        if q.layer == Layer::Base {
            c[3] = 255;
        }
        if c[3] > 0 {
            ui_state.color = c;
            ui_state.remember_color(c);
        }
        return;
    }
    let mut targets = vec![q];
    if ui_state.mirror {
        if let Some(m) = model.mirrored(&q) {
            targets.push(*m);
        }
    }
    for t in targets {
        if tool == Tool::Fill {
            let mut c = ui_state.color;
            if t.layer == Layer::Base {
                c[3] = 255;
            }
            flood_fill(&mut ed.image, t.face, t.u, t.v, c);
            continue;
        }
        for (u, v) in brush_texels(&t, ui_state.brush) {
            let old = ed.image.get(u, v);
            let new = match tool {
                Tool::Pencil => {
                    let mut c = ui_state.color;
                    if t.layer == Layer::Base {
                        c[3] = 255;
                    }
                    c
                }
                Tool::Eraser => {
                    if t.layer == Layer::Base {
                        continue;
                    }
                    [0, 0, 0, 0]
                }
                Tool::Darken | Tool::Lighten => {
                    if old[3] == 0 || !ui_state.stroke_done.insert((u, v)) {
                        continue;
                    }
                    let f = |c: u8| -> u8 {
                        if tool == Tool::Darken {
                            (c as f32 * 0.86) as u8
                        } else {
                            (c as f32 + (255.0 - c as f32) * 0.16) as u8
                        }
                    };
                    [f(old[0]), f(old[1]), f(old[2]), old[3]]
                }
                Tool::Fill | Tool::Picker => unreachable!(),
            };
            if new != old {
                ed.image.set(u, v, new);
            }
        }
    }
}

fn viewport(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let cape_mode = app.skins_ui.mode == Mode::Cape;
    let app_elytra = app.skins_ui.cape.elytra;
    // The player model (and skin) the cape is shown on, in cape mode.
    let player: Option<(Arc<Model>, SkinImage)> = if cape_mode && app.skins_ui.cape.show_player {
        let (img, arms) = app.cape_preview_skin();
        Some((app.skins_ui.model(img.is_legacy(), arms), img))
    } else {
        None
    };
    let model = if cape_mode {
        if app.skins_ui.cape.editing.is_none() {
            ui.label("No cape open. Make a new one or pick a template.");
            return;
        }
        if app.skins_ui.cape.elytra {
            app.skins_ui.cape.elytra_model.clone()
        } else {
            app.skins_ui.cape.model.clone()
        }
    } else {
        let Some((legacy, arms)) = app
            .skins_ui
            .editing
            .as_ref()
            .map(|e| (e.image.is_legacy(), e.arms))
        else {
            ui.label("No skin open.");
            return;
        };
        app.skins_ui.model(legacy, arms)
    };
    let size = egui::vec2(ui.available_width(), ui.available_height() - 52.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let st = &mut app.skins_ui;

    let pick_layer = match st.paint_layer {
        PaintLayer::Auto => None,
        PaintLayer::Base => Some(Layer::Base),
        PaintLayer::Overlay => Some(Layer::Overlay),
    };
    let (pointer_pos, pressed, down, alt, scroll, secondary, middle) = ui.input(|i| {
        (
            i.pointer.hover_pos(),
            i.pointer.button_pressed(PointerButton::Primary),
            i.pointer.button_down(PointerButton::Primary),
            i.modifiers.alt,
            i.smooth_scroll_delta.y,
            i.pointer.button_down(PointerButton::Secondary),
            i.pointer.button_down(PointerButton::Middle),
        )
    });
    let hover = pointer_pos.filter(|p| rect.contains(*p) && response.hovered());
    let hit = hover.and_then(|p| skin::pick(&st.last_drawn, &model, p, pick_layer));

    // --- input
    if response.hovered() && scroll != 0.0 {
        st.camera.distance = (st.camera.distance * (1.0 - scroll * 0.0015)).clamp(22.0, 140.0);
    }
    if pressed && hover.is_some() {
        if hit.is_some() {
            st.stroke = true;
            st.stroke_done.clear();
            st.last_pointer = None;
            if let Some(ed) = doc_mut!(st) {
                ed.checkpoint();
            }
        } else {
            st.rotating = true;
        }
    }
    if !down {
        if st.stroke {
            // drop an empty undo step
            if let Some(ed) = doc_mut!(st) {
                if ed.undo.last() == Some(&ed.image) {
                    ed.undo.pop();
                } else {
                    ed.dirty = true;
                }
            }
            if matches!(st.tool, Tool::Pencil | Tool::Fill) && !alt {
                let c = st.color;
                st.remember_color(c);
            }
        }
        st.stroke = false;
        st.rotating = false;
        st.last_pointer = None;
    }
    let delta = response.drag_delta();
    if st.rotating || ((secondary || middle) && response.dragged()) {
        st.camera.yaw += delta.x * 0.012;
        st.camera.pitch = (st.camera.pitch + delta.y * 0.01).clamp(-1.45, 1.45);
    }
    if st.stroke {
        if let Some(p) = hover {
            let one_shot = matches!(st.tool, Tool::Fill | Tool::Picker) || alt;
            if one_shot {
                if pressed {
                    if let Some(qi) = hit {
                        apply_tool(st, &model, qi, alt);
                    }
                }
            } else {
                // interpolate so fast strokes leave no gaps
                let from = st.last_pointer.unwrap_or(p);
                let steps = ((p - from).length() / 2.0).ceil().max(1.0) as usize;
                let mut seen = HashSet::new();
                for s in 1..=steps {
                    let t = s as f32 / steps as f32;
                    let pt = from + (p - from) * t;
                    if let Some(qi) = skin::pick(&st.last_drawn, &model, pt, pick_layer) {
                        if seen.insert(qi) {
                            apply_tool(st, &model, qi, false);
                        }
                    }
                }
                st.last_pointer = Some(p);
            }
        }
    }

    // --- draw
    let mut highlight = Vec::new();
    if let Some(qi) = hit {
        let q = model.quads[qi];
        let texels = if matches!(st.tool, Tool::Fill | Tool::Picker) { vec![(q.u, q.v)] } else { brush_texels(&q, st.brush) };
        highlight.extend(texels.into_iter().map(|(u, v)| (u, v, q.layer)));
        if st.mirror && st.tool != Tool::Picker {
            if let Some(m) = model.mirrored(&q) {
                highlight.push((m.u, m.v, m.layer));
            }
        }
    }
    // Animation clock (paused: the pose holds still, easier to paint).
    if st.pose.animated() && !st.pose_paused {
        st.pose_time += ui.input(|i| i.stable_dt).min(0.1);
        ui.ctx().request_repaint();
    }
    let opts = if cape_mode {
        RenderOptions {
            grid: st.grid,
            highlight,
            background: None,
            pose: st.pose,
            time: st.pose_time,
            ..Default::default()
        }
    } else {
        RenderOptions {
            show_base: st.show_base,
            show_overlay: st.show_overlay,
            parts: st.parts,
            spread: st.spread,
            ghost_overlay: st.paint_layer == PaintLayer::Overlay,
            grid: st.grid,
            highlight,
            background: None,
            pose: st.pose,
            time: st.pose_time,
        }
    };
    let ed = match st.mode {
        Mode::Skin => st.editing.as_ref(),
        Mode::Cape => st.cape.editing.as_ref(),
    };
    let Some(ed) = ed else { return };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 8.0, pal.panel);
    let mut scene: Vec<(&Model, &SkinImage)> = vec![(&model, &ed.image)];
    if let Some((m, img)) = &player {
        scene.push((m, img));
    }
    st.last_drawn = skin::render_scene(&painter, rect, &scene, &st.camera, &opts);

    if let Some(qi) = hit {
        let q = model.quads[qi];
        let c = ed.image.get(q.u, q.v);
        let layer = if cape_mode {
            if q.u >= 22 {
                "elytra"
            } else if skin::CAPE_OUTER.contains(q.u, q.v) {
                "outside"
            } else if skin::CAPE_INNER.contains(q.u, q.v) {
                "inside"
            } else {
                "edge"
            }
        } else if q.layer == Layer::Base {
            "base"
        } else {
            "overlay"
        };
        painter.text(
            rect.left_bottom() + egui::vec2(10.0, -10.0),
            egui::Align2::LEFT_BOTTOM,
            format!(
                "{} · {layer} · pixel {},{} · #{:02X}{:02X}{:02X}{}",
                if cape_mode && app_elytra { "Elytra" } else if cape_mode { "Cape" } else { q.part.label() },
                q.u,
                q.v,
                c[0],
                c[1],
                c[2],
                if c[3] < 255 { format!(" α{}", c[3]) } else { String::new() }
            ),
            egui::FontId::proportional(13.0),
            pal.dim,
        );
    }
    response.on_hover_cursor(if hit.is_some() {
        egui::CursorIcon::Crosshair
    } else {
        egui::CursorIcon::Grab
    });
    ui.add(egui::Label::new(widgets::dim(
        "Left-click paints · drag empty space or right-drag to rotate · scroll to zoom · Alt+click picks a colour · Ctrl+Z / Ctrl+Y",
        &pal,
    )).truncate());
    ui.horizontal(|ui| {
        ui.label(widgets::dim("View:", &pal));
        for (label, yaw) in [("Front", 0.0), ("Side", std::f32::consts::FRAC_PI_2), ("Back", std::f32::consts::PI)] {
            if ui.small_button(label).clicked() {
                app.skins_ui.camera.yaw = yaw;
                app.skins_ui.camera.pitch = 0.1;
            }
        }
        if ui.small_button("⟲ Reset").clicked() {
            app.skins_ui.camera = if cape_mode { capes::back_camera() } else { Camera::default() };
        }
    });
}

fn swatch(ui: &mut Ui, c: [u8; 4], selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), Sense::click());
    let p = ui.painter();
    if c[3] < 255 {
        // checkerboard behind transparent colours
        p.rect_filled(rect, 3.0, Color32::from_gray(200));
        let h = rect.width() / 2.0;
        p.rect_filled(egui::Rect::from_min_size(rect.min, egui::vec2(h, h)), 0.0, Color32::from_gray(120));
        p.rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(h, h), egui::vec2(h, h)), 0.0, Color32::from_gray(120));
    }
    p.rect_filled(rect, 3.0, Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]));
    p.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(if selected { 2.0_f32 } else { 1.0 }, if selected { Color32::WHITE } else { Color32::from_black_alpha(120) }),
        egui::StrokeKind::Inside,
    );
    resp
}

const PALETTE: [[u8; 3]; 24] = [
    [0, 0, 0], [64, 64, 64], [128, 128, 128], [192, 192, 192], [255, 255, 255], [96, 56, 19],
    [219, 172, 132], [241, 194, 125], [141, 85, 36], [198, 134, 66], [255, 219, 172], [224, 172, 105],
    [200, 40, 40], [240, 120, 30], [250, 210, 40], [80, 170, 60], [30, 110, 50], [40, 170, 170],
    [52, 120, 196], [30, 50, 140], [120, 60, 180], [220, 80, 160], [120, 80, 50], [58, 62, 84],
];

fn tools_panel(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut save = false;
    let mut export = false;
    let mut to_modern = false;
    let mut to_legacy = false;
    let mut play_with: Option<String> = None;
    let playing = app.config.play_skin.clone();
    let st = &mut app.skins_ui;
    let Some(ed) = st.editing.as_mut() else {
        return;
    };

    widgets::card(ui, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Name").strong());
            if ed.dirty {
                ui.label(RichText::new("• unsaved").color(pal.warn));
            }
        });
        ui.add(egui::TextEdit::singleline(&mut ed.name).desired_width(f32::INFINITY));
        ui.horizontal(|ui| {
            if widgets::accent_button(ui, &pal, "✔ Save").on_hover_text("Save to skins/ (Ctrl+S). Change the name first to save a copy.").clicked() {
                save = true;
            }
            if ui.button("⬆ Export…").on_hover_text("Save a copy of the PNG anywhere").clicked() {
                export = true;
            }
        });
        if let Some(saved) = ed.saved_name.clone() {
            let active = playing == saved;
            if ui
                .add_enabled(!active, egui::Button::new(if active { "▶ Playing with this skin" } else { "▶ Play with this skin" }))
                .on_hover_text("Use this skin when you press Play (choose on the Play screen too)")
                .clicked()
            {
                play_with = Some(saved);
            }
        }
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
        ui.label(RichText::new("Model").strong());
        if ed.image.is_legacy() {
            widgets::badge(ui, "64×32 legacy", pal.warn);
            ui.label(widgets::dim(
                "Old format: the left arm and leg mirror the right ones, and only the head has an overlay. Arms are always classic.",
                &pal,
            ));
            if ui.button("Convert to 64×64").on_hover_text("Converts the way Minecraft does, so the left arm and leg can be painted separately").clicked() {
                to_modern = true;
            }
        } else {
            widgets::badge(ui, "64×64", pal.accent);
            ui.horizontal(|ui| {
                let before = ed.arms;
                ui.selectable_value(&mut ed.arms, ArmModel::Classic, "Classic arms");
                ui.selectable_value(&mut ed.arms, ArmModel::Slim, "Slim arms");
                if ed.arms != before {
                    ed.dirty = true;
                }
            });
            if ui.button("Convert to legacy 64×32…").clicked() {
                to_legacy = true;
            }
        }
    });
    ui.add_space(8.0);

    widgets::card(ui, &pal, |ui| {
        ui.label(RichText::new("Tools").strong());
        egui::Grid::new("skin_tools").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, t) in Tool::ALL.iter().enumerate() {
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
        ui.add_space(4.0);
        ui.label("Paint on");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut st.paint_layer, PaintLayer::Auto, "What I see")
                .on_hover_text("Paint whatever pixel is under the cursor");
            ui.selectable_value(&mut st.paint_layer, PaintLayer::Base, "Base");
            ui.selectable_value(&mut st.paint_layer, PaintLayer::Overlay, "Overlay")
                .on_hover_text("Paint the outer layer (hat, jacket, sleeves, pants). Empty overlay pixels are shown as a faint shell.");
        });
    });
    ui.add_space(8.0);

    colour_card(ui, &pal, st);
    ui.add_space(8.0);

    pose_card(ui, &pal, st);
    ui.add_space(8.0);

    widgets::card(ui, &pal, |ui| {
        ui.label(RichText::new("View").strong());
        ui.horizontal(|ui| {
            ui.checkbox(&mut st.show_base, "Base");
            ui.checkbox(&mut st.show_overlay, "Overlay");
            ui.checkbox(&mut st.grid, "Grid");
        });
        ui.add(egui::Slider::new(&mut st.spread, 0.0..=6.0).text("Separate parts"))
            .on_hover_text("Pull the arms, legs and head apart to reach the sides that face each other");
        ui.label(widgets::dim("Show parts", &pal));
        egui::Grid::new("skin_parts").num_columns(2).show(ui, |ui| {
            for (i, p) in BodyPart::ALL.iter().enumerate() {
                ui.checkbox(&mut st.parts[p.index()], p.label());
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
        if ui.small_button("Show all").clicked() {
            st.parts = [true; 6];
            st.show_base = true;
            st.show_overlay = true;
        }
    });

    if to_modern {
        if let Some(ed) = st.editing.as_mut() {
            ed.checkpoint();
            ed.image = ed.image.to_modern();
            ed.arms = ArmModel::Classic;
            ed.dirty = true;
        }
    }
    if to_legacy {
        st.pending = Some(Pending::ToLegacy);
    }
    if save {
        app.save_current_skin(false);
    }
    if let Some(name) = play_with {
        app.config.play_skin = name;
        app.save_config();
        app.toast(ToastKind::Success, "This skin will be used when you press Play");
    }
    if export {
        app.export_skin();
    }
}

/// Pose / animation preview: still, walk, run, wave, sit.
pub(super) fn pose_card(ui: &mut Ui, pal: &crate::theme::Palette, st: &mut SkinsUi) {
    widgets::card(ui, pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Pose").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if st.pose.animated() {
                    let label = if st.pose_paused { "▶ Play" } else { "⏸ Pause" };
                    if ui.small_button(label).on_hover_text("Pause to paint on a pose").clicked() {
                        st.pose_paused = !st.pose_paused;
                    }
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            for p in skin::Pose::ALL {
                if ui.selectable_label(st.pose == p, p.label()).clicked() {
                    st.pose = p;
                    st.pose_paused = false;
                }
            }
        });
        ui.label(widgets::dim("See the skin move. You can keep painting while it does.", pal));
    });
}

/// The colour picker, palette and recent colours.
fn colour_card(ui: &mut Ui, pal: &crate::theme::Palette, st: &mut SkinsUi) {
    let pal = *pal;
    widgets::card(ui, &pal, |ui| {
        ui.label(RichText::new("Colour").strong());
        ui.horizontal(|ui| {
            let mut c = Color32::from_rgba_unmultiplied(st.color[0], st.color[1], st.color[2], st.color[3]);
            if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::OnlyBlend).changed() {
                st.color = c.to_srgba_unmultiplied();
            }
            let mut hex = format!("#{:02X}{:02X}{:02X}", st.color[0], st.color[1], st.color[2]);
            if ui.add(egui::TextEdit::singleline(&mut hex).desired_width(80.0).font(egui::TextStyle::Monospace)).changed() {
                if let Some(rgb) = parse_hex(&hex) {
                    st.color = [rgb[0], rgb[1], rgb[2], st.color[3]];
                }
            }
        });
        if st.color[3] < 255 {
            ui.label(widgets::dim("Transparent colours only show on the overlay.", &pal));
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            for rgb in PALETTE {
                let c = [rgb[0], rgb[1], rgb[2], 255];
                if swatch(ui, c, st.color == c).clicked() {
                    st.color = c;
                }
            }
        });
        if !st.recent.is_empty() {
            ui.add_space(4.0);
            ui.label(widgets::dim("Recent", &pal));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                for c in st.recent.clone() {
                    if swatch(ui, c, st.color == c).clicked() {
                        st.color = c;
                    }
                }
            });
        }
    });
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(s, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

fn new_dialog(app: &mut McApp, ctx: &egui::Context) {
    let Some(d) = app.skins_ui.new_dialog.as_mut() else {
        return;
    };
    let mut open = true;
    let mut create = false;
    let has_current = app.skins_ui.editing.is_some();
    egui::Window::new("New skin")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            egui::Grid::new("new_skin").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut d.name);
                ui.end_row();
                ui.label("Format");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut d.legacy, false, "64×64 (modern)");
                    ui.selectable_value(&mut d.legacy, true, "64×32 (legacy)")
                        .on_hover_text("For Minecraft before 1.8: mirrored limbs, overlay on the head only");
                });
                ui.end_row();
                ui.label("Arms");
                ui.add_enabled_ui(!d.legacy, |ui| {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut d.arms, ArmModel::Classic, "Classic (4 px)");
                        ui.selectable_value(&mut d.arms, ArmModel::Slim, "Slim (3 px)");
                    });
                });
                ui.end_row();
                ui.label("Start from");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut d.template, Template::Starter, "Starter character");
                    ui.selectable_value(&mut d.template, Template::Blank, "Blank");
                    if has_current {
                        ui.selectable_value(&mut d.template, Template::CopyCurrent, "Copy of current");
                    }
                });
                ui.end_row();
            });
            ui.add_space(8.0);
            if let Err(e) = valid_name(&d.name) {
                ui.label(RichText::new(e).color(app.pal.warn));
            } else if ui.button("Create").clicked() {
                create = true;
            }
        });
    if create {
        let d = app.skins_ui.new_dialog.take().expect("dialog open");
        let arms = if d.legacy { ArmModel::Classic } else { d.arms };
        let image = match d.template {
            Template::Starter => skin::starter(d.legacy, arms),
            Template::Blank => skin::blank(d.legacy, arms),
            Template::CopyCurrent => {
                let cur = app.skins_ui.editing.as_ref().map(|e| e.image.clone());
                match cur {
                    Some(img) if d.legacy => img.to_legacy(),
                    Some(img) => img.to_modern(),
                    None => skin::starter(d.legacy, arms),
                }
            }
        };
        let name = d.name.trim().to_string();
        app.skins_ui.editing = Some(Editing::new(name, image, arms, false));
    } else if !open {
        app.skins_ui.new_dialog = None;
    }
}

fn pending_dialog(app: &mut McApp, ctx: &egui::Context) {
    let Some(pending) = &app.skins_ui.pending else {
        return;
    };
    let pal = app.pal;
    let (title, text, ok) = match pending {
        Pending::Discard(_) => (
            "Unsaved changes",
            format!(
                "This {} has changes that are not saved. Discard them?",
                if app.skins_ui.mode == Mode::Cape { "cape" } else { "skin" }
            ),
            "Discard changes",
        ),
        Pending::OverwriteCape => (
            "Replace cape?",
            format!(
                "A cape named \"{}\" already exists. Replace it?",
                app.skins_ui.cape.editing.as_ref().map(|e| e.name.trim()).unwrap_or_default()
            ),
            "Replace",
        ),
        Pending::DeleteCape(n) => (
            "Delete cape?",
            format!("Move \"{n}\" to the recycle bin?"),
            "Delete",
        ),
        Pending::Overwrite => (
            "Replace skin?",
            format!(
                "A skin named \"{}\" already exists. Replace it?",
                app.skins_ui.editing.as_ref().map(|e| e.name.trim()).unwrap_or_default()
            ),
            "Replace",
        ),
        Pending::Delete(n) => (
            "Delete skin?",
            format!("Move \"{n}\" to the recycle bin?"),
            "Delete",
        ),
        Pending::ToLegacy => (
            "Convert to legacy 64×32?",
            "The legacy format has no separate left arm and leg and no overlay on the body, arms and legs. \
             Those parts will be lost (Undo brings them back until you close the launcher)."
                .to_string(),
            "Convert",
        ),
    };
    let mut decision = None;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.label(text);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button(RichText::new(ok).color(pal.danger)).clicked() {
                    decision = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    decision = Some(false);
                }
            });
        });
    let Some(yes) = decision else { return };
    let pending = app.skins_ui.pending.take().expect("pending");
    if !yes {
        return;
    }
    match pending {
        Pending::Discard(after) => match *after {
            AfterDiscard::Open(n) => app.open_skin(&n),
            AfterDiscard::New => open_new_dialog(app),
            AfterDiscard::OpenCape(n) => app.open_cape(&n),
            AfterDiscard::NewCape(name, img) => app.new_cape(name, img),
        },
        Pending::OverwriteCape => app.save_current_cape(true),
        Pending::DeleteCape(n) => app.delete_cape(&n),
        Pending::Overwrite => app.save_current_skin(true),
        Pending::Delete(n) => app.delete_skin(&n),
        Pending::ToLegacy => {
            if let Some(ed) = app.skins_ui.editing.as_mut() {
                ed.checkpoint();
                ed.image = ed.image.to_legacy();
                ed.arms = ArmModel::Classic;
                ed.dirty = true;
            }
        }
    }
}

/// Characters gallery: preview the bundled characters in 3D, add one to
/// your skins, or play as it straight away.
fn gallery(app: &mut McApp, ctx: &egui::Context) {
    use crate::characters::{bundled, Group};
    if !app.skins_ui.gallery_open {
        return;
    }
    let pal = app.pal;
    let all = bundled();
    let mut open = true;
    let mut action: Option<(usize, bool)> = None; // (index, play as)
    let categories: Vec<String> = {
        let mut c: Vec<String> = all.iter().map(|c| c.category.clone()).filter(|c| !c.is_empty()).collect();
        c.sort();
        c.dedup();
        c
    };
    let cam = Camera { yaw: 0.5, pitch: 0.12, distance: 62.0, target_y: 16.0 };
    egui::Window::new("🎭 Characters")
        .collapsible(false)
        .default_size([780.0, 560.0])
        .open(&mut open)
        .show(ctx, |ui| {
            let st = &mut app.skins_ui;
            ui.horizontal(|ui| {
                ui.label(widgets::dim("Show:", &pal));
                for (label, g) in [("All", None), ("Boys", Some(Group::Boys)), ("Girls", Some(Group::Girls))] {
                    if ui.selectable_label(st.gallery_group == g, label).clicked() {
                        st.gallery_group = g;
                        st.gallery_selected = None;
                    }
                }
                ui.separator();
                if ui.selectable_label(st.gallery_category.is_none(), "Any style").clicked() {
                    st.gallery_category = None;
                    st.gallery_selected = None;
                }
                for c in &categories {
                    if ui.selectable_label(st.gallery_category.as_ref() == Some(c), c).clicked() {
                        st.gallery_category = Some(c.clone());
                        st.gallery_selected = None;
                    }
                }
            });
            ui.add_space(6.0);
            let shown: Vec<usize> = (0..all.len())
                .filter(|&i| st.gallery_group.is_none_or(|g| all[i].group == g))
                .filter(|&i| st.gallery_category.as_ref().is_none_or(|c| &all[i].category == c))
                .collect();
            // selected character: big preview + actions
            if let Some(sel) = st.gallery_selected.filter(|i| shown.contains(i)) {
                let c = &all[sel];
                ui.horizontal(|ui| {
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(150.0, 200.0), Sense::drag());
                    if resp.dragged() {
                        st.camera.yaw += resp.drag_delta().x * 0.012;
                    }
                    let model = st.model(c.image.is_legacy(), c.arms);
                    let big = Camera { yaw: st.camera.yaw, ..cam };
                    skin::render(ui.painter(), rect, &model, &c.image, &big, &RenderOptions { background: Some(pal.panel), ..Default::default() });
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&c.name).strong().size(18.0));
                        ui.label(widgets::dim(
                            format!(
                                "{} · {} · {} arms",
                                c.group.label(),
                                c.category,
                                if c.arms == ArmModel::Slim { "slim" } else { "classic" }
                            ),
                            &pal,
                        ));
                        ui.label(widgets::dim("Drag the preview to turn it.", &pal));
                        ui.add_space(8.0);
                        if widgets::accent_button(ui, &pal, "▶ Play as this character").clicked() {
                            action = Some((sel, true));
                        }
                        if ui.button("+ Add to my skins (edit it)").clicked() {
                            action = Some((sel, false));
                        }
                    });
                });
                ui.separator();
            } else {
                ui.label(widgets::dim("Click a character to preview it.", &pal));
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    for &i in &shown {
                        let c = &all[i];
                        let selected = st.gallery_selected == Some(i);
                        let resp = widgets::clickable_area(ui, egui::vec2(104.0, 150.0), |ui| {
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(104.0, 128.0), Sense::hover());
                            // only draw cards that are on screen
                            if ui.is_rect_visible(rect) {
                                let model = st.model(c.image.is_legacy(), c.arms);
                                skin::render(ui.painter(), rect, &model, &c.image, &cam, &RenderOptions { background: Some(pal.panel), ..Default::default() });
                            }
                            ui.add(egui::Label::new(RichText::new(&c.name).size(12.0)).truncate());
                        });
                        if selected {
                            ui.painter().rect_stroke(resp.rect, 8.0, egui::Stroke::new(2.0_f32, pal.accent), egui::StrokeKind::Outside);
                        }
                        if resp.clicked() {
                            st.gallery_selected = Some(i);
                        }
                        resp.on_hover_text(format!("{} · {}", c.group.label(), c.category));
                    }
                });
            });
        });
    if let Some((i, play)) = action {
        let c = &all[i];
        match app.add_to_library(&c.name, c.image.clone(), c.arms) {
            Ok(name) => {
                if play {
                    app.config.play_skin = name.clone();
                    app.save_config();
                    app.toast(ToastKind::Success, format!("You'll play as \"{name}\" next time you press Play"));
                    app.skins_ui.gallery_open = false;
                } else {
                    app.toast(ToastKind::Success, format!("Added \"{name}\" to your skins"));
                    if !app.skins_ui.editing.as_ref().is_some_and(|e| e.dirty) {
                        app.open_skin(&name);
                        app.skins_ui.gallery_open = false;
                    }
                }
            }
            Err(e) => app.toast(ToastKind::Error, format!("Could not add {}: {e}", c.name)),
        }
    }
    if !open {
        app.skins_ui.gallery_open = false;
    }
}

/// Is every dropped file a PNG (then it is a skin import)?
pub fn all_png(files: &[PathBuf]) -> bool {
    !files.is_empty() && files.iter().all(|p| is_png(p))
}

/// On the Skins screen, PNGs and zips of PNGs are skin imports.
pub fn skin_drop(files: &[PathBuf]) -> bool {
    !files.is_empty()
        && files
            .iter()
            .all(|p| is_png(p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")))
}

fn is_png(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))
}

/// "Join as" on the Play screen: which character (skin) and which cape (worn
/// on the elytra) the game starts with, with a turning 3D preview of both.
pub fn join_as_card(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    if !app.skins_ui.loaded {
        app.reload_skins();
    }
    if !app.skins_ui.cape.loaded {
        app.reload_capes();
    }
    let mut skin = app.config.play_skin.clone();
    if !skin.is_empty() && !app.skins_ui.library.iter().any(|e| e.name == skin) {
        skin.clear(); // deleted or renamed
    }
    let mut cape = app.config.play_cape.clone();
    if !cape.is_empty() && !app.skins_ui.cape.library.iter().any(|c| c.name == cape) {
        cape.clear();
    }
    let mut go_skins = false;
    let mut go_capes = false;
    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            // the character walking, slowly turning to show the cape
            let (rect, _) = ui.allocate_exact_size(egui::vec2(92.0, 138.0), Sense::hover());
            let painter = ui.painter_at(rect);
            painter.rect_filled(rect, 8.0, pal.panel);
            let t = ui.input(|i| i.time) as f32;
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            let entry = app.skins_ui.library.iter().find(|e| e.name == skin).map(|e| (e.image.clone(), e.arms));
            if let Some((img, arms)) = entry {
                let model = app.skins_ui.model(img.is_legacy(), arms);
                let cam = Camera { yaw: 0.6 + t * 0.5, pitch: 0.1, distance: 66.0, target_y: 16.0 };
                let opts = RenderOptions { pose: skin::Pose::Walk, time: t, ..Default::default() };
                let cape_img = app.skins_ui.cape.library.iter().find(|c| c.name == cape).map(|c| c.image.clone());
                let cape_model = app.skins_ui.cape.model.clone();
                let mut scene: Vec<(&Model, &SkinImage)> = vec![(&model, &img)];
                if let Some(ci) = &cape_img {
                    scene.push((&cape_model, ci));
                }
                skin::render_scene(&painter, rect, &scene, &cam, &opts);
            } else {
                painter.text(rect.center(), egui::Align2::CENTER_CENTER, "👤", egui::FontId::proportional(40.0), pal.dim);
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.label(RichText::new("Join as").strong());
                ui.add_space(2.0);
                egui::Grid::new("join_as").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                    ui.label(widgets::dim("Character", &pal));
                    ui.horizontal(|ui| {
                        let label = if skin.is_empty() { "Game default".to_string() } else { skin.clone() };
                        egui::ComboBox::from_id_salt("join_skin").selected_text(label).width(200.0).height(320.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut skin, String::new(), "Game default");
                            for e in &app.skins_ui.library {
                                let fmt = if e.image.is_legacy() {
                                    "64×32"
                                } else if e.arms == ArmModel::Slim {
                                    "slim"
                                } else {
                                    "classic"
                                };
                                ui.selectable_value(&mut skin, e.name.clone(), format!("{}  ({fmt})", e.name));
                            }
                        });
                        if ui.button("🎭 Characters…").on_hover_text("140 ready-made characters: pick one to play as").clicked() {
                            app.skins_ui.gallery_open = true;
                        }
                        if ui.small_button("✏").on_hover_text("Edit skins").clicked() {
                            go_skins = true;
                        }
                    });
                    ui.end_row();
                    ui.label(widgets::dim("Cape / elytra", &pal));
                    ui.horizontal(|ui| {
                        let label = if cape.is_empty() { "No cape".to_string() } else { cape.clone() };
                        egui::ComboBox::from_id_salt("join_cape").selected_text(label).width(200.0).height(320.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut cape, String::new(), "No cape");
                            for c in &app.skins_ui.cape.library {
                                ui.selectable_value(&mut cape, c.name.clone(), &c.name);
                            }
                        });
                        if ui.small_button("✏").on_hover_text("Make or paint capes").clicked() {
                            go_capes = true;
                        }
                    });
                    ui.end_row();
                });
                ui.label(widgets::dim(
                    "Put on when the game starts: you see your character on yourself (F5), and the cape's design on your elytra (Minecraft 1.9+). Other players see the defaults.",
                    &pal,
                ));
            });
        });
    });
    if skin != app.config.play_skin || cape != app.config.play_cape {
        app.config.play_skin = skin;
        app.config.play_cape = cape;
        app.save_config();
    }
    if go_skins {
        app.set_skin_mode(Mode::Skin);
        app.screen = crate::app::Screen::Skins;
    }
    if go_capes {
        app.set_skin_mode(Mode::Cape);
        app.screen = crate::app::Screen::Skins;
    }
    // the characters gallery works from the Play screen too
    if app.screen == crate::app::Screen::Play {
        gallery(app, ui.ctx());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("My skin").is_ok());
        assert!(valid_name("").is_err());
        assert!(valid_name("a/b").is_err());
        assert!(valid_name(".hidden").is_err());
        assert!(valid_name("what?").is_err());
        let lib = vec![SkinEntry {
            name: "Skin".into(),
            image: SkinImage::new(false),
            arms: ArmModel::Classic,
        }];
        assert_eq!(unique_name(&lib, "skin"), "skin 2");
        assert_eq!(unique_name(&lib, "a/b"), "a_b");
    }

    #[test]
    fn arm_guess() {
        assert_eq!(guess_arms(&skin::starter(false, ArmModel::Slim)), ArmModel::Slim);
        assert_eq!(guess_arms(&skin::starter(false, ArmModel::Classic)), ArmModel::Classic);
        assert_eq!(guess_arms(&skin::starter(true, ArmModel::Classic)), ArmModel::Classic);
    }

    #[test]
    fn save_and_load() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LauncherPaths::new(dir.path().to_path_buf());
        let safe = SafePath::new(dir.path()).unwrap();
        let img = skin::starter(true, ArmModel::Classic);
        save_skin(&safe, &paths, "Old", &img, ArmModel::Classic).unwrap();
        let img2 = skin::starter(false, ArmModel::Slim);
        save_skin(&safe, &paths, "New", &img2, ArmModel::Slim).unwrap();
        let (lib, errors) = load_library(&paths);
        assert!(errors.is_empty());
        assert_eq!(lib.len(), 2);
        let old = lib.iter().find(|e| e.name == "Old").unwrap();
        assert!(old.image.is_legacy());
        assert_eq!(old.image, img);
        let new = lib.iter().find(|e| e.name == "New").unwrap();
        assert_eq!(new.arms, ArmModel::Slim);
    }

    #[test]
    fn fill_stays_in_face() {
        let mut img = skin::blank(false, ArmModel::Classic);
        let face = skin::FaceRect { u: 8, v: 8, w: 8, h: 8 };
        flood_fill(&mut img, face, 10, 10, [1, 2, 3, 255]);
        assert_eq!(img.get(8, 8), [1, 2, 3, 255]);
        assert_eq!(img.get(15, 15), [1, 2, 3, 255]);
        assert_eq!(img.get(16, 8), [200, 200, 200, 255]);
        assert_eq!(img.get(7, 8), [200, 200, 200, 255]);
    }
}
