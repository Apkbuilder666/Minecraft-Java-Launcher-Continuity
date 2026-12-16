//! Worlds → Screenshots: every screenshot of an instance as thumbnails, a
//! full-size viewer, copy to the clipboard, and delete (to the recycle bin).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local};
use eframe::egui::{self, Color32, RichText, Sense, Ui};

use crate::app::{McApp, ToastKind};
use crate::views::settings::open_path;
use crate::widgets;
use crate::worlds::human_size;

/// Thumbnails are made this big (longest side).
const THUMB: u32 = 320;
/// The viewer shows at most this many pixels on the longest side.
const FULL: u32 = 2560;

#[derive(Debug, Clone, PartialEq)]
pub struct Shot {
    pub path: PathBuf,
    pub name: String,
    pub taken: DateTime<Local>,
    pub size: u64,
}

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

#[derive(Default)]
pub struct ShotsUi {
    loaded_for: Option<String>,
    shots: Vec<Shot>,
    thumbs: HashMap<PathBuf, Thumb>,
    /// Index into `shots` of the picture in the viewer.
    viewing: Option<usize>,
    full: Option<(PathBuf, egui::TextureHandle)>,
    confirm_delete: Option<PathBuf>,
    /// Folder fingerprint and when it was read (new screenshots show up).
    watch: Option<(u64, Instant)>,
}

fn is_picture(p: &Path) -> bool {
    p.is_file()
        && p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "png" | "jpg" | "jpeg"))
}

/// When a screenshot was taken, from Minecraft's file name
/// (`2026-12-14_18.03.00.png`, maybe with a `_2` suffix).
fn taken_from_name(name: &str) -> Option<DateTime<Local>> {
    use chrono::TimeZone;
    let stamp = name.get(..19)?;
    let naive = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H.%M.%S").ok()?;
    Local.from_local_datetime(&naive).single()
}

/// Screenshots of an instance, newest first.
pub fn list_shots(instance_dir: &Path) -> Vec<Shot> {
    let Ok(rd) = std::fs::read_dir(instance_dir.join("screenshots")) else {
        return Vec::new();
    };
    let mut out: Vec<Shot> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_picture(p))
        .filter_map(|p| {
            let meta = std::fs::metadata(&p).ok()?;
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some(Shot {
                taken: taken_from_name(&name)
                    .or_else(|| meta.modified().ok().map(DateTime::<Local>::from))
                    .unwrap_or_else(Local::now),
                name,
                size: meta.len(),
                path: p,
            })
        })
        .collect();
    out.sort_by(|a, b| b.taken.cmp(&a.taken).then_with(|| b.name.cmp(&a.name)));
    out
}

/// Decode a picture, scaled down to at most `max` pixels on its longest side.
fn decode(path: &Path, max: u32) -> Option<egui::ColorImage> {
    let img = image::open(path).ok()?;
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    let rgba = img.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw()))
}

impl McApp {
    fn refresh_shots(&mut self, instance: &str) {
        let dir = self.services().paths.instance_dir(instance);
        let shots = list_shots(&dir);
        let st = &mut self.worlds_ui.shots;
        st.thumbs.retain(|p, _| shots.iter().any(|s| &s.path == p));
        if st.viewing.is_some_and(|i| i >= shots.len()) {
            st.viewing = None;
        }
        st.shots = shots;
        st.loaded_for = Some(instance.to_string());
        // Thumbnails load one after another in the background.
        let missing: Vec<PathBuf> = st.shots.iter().map(|s| s.path.clone()).filter(|p| !st.thumbs.contains_key(p)).collect();
        for p in &missing {
            st.thumbs.insert(p.clone(), Thumb::Loading);
        }
        if missing.is_empty() {
            return;
        }
        let b = self.backend.clone();
        self.backend.spawn(async move {
            for p in missing {
                let p2 = p.clone();
                let img = tokio::task::spawn_blocking(move || decode(&p2, THUMB)).await.ok().flatten();
                let ctx = b.ctx();
                let tex = img.map(|i| ctx.load_texture(p.to_string_lossy(), i, egui::TextureOptions::LINEAR));
                b.apply(move |app| {
                    app.worlds_ui.shots.thumbs.insert(p, tex.map(Thumb::Ready).unwrap_or(Thumb::Failed));
                });
            }
        });
    }

    /// Load the picture shown in the viewer at a larger size.
    fn load_full(&mut self, path: PathBuf) {
        if self.worlds_ui.shots.full.as_ref().is_some_and(|(p, _)| *p == path) {
            return;
        }
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let p2 = path.clone();
            let img = tokio::task::spawn_blocking(move || decode(&p2, FULL)).await.ok().flatten();
            let ctx = b.ctx();
            if let Some(img) = img {
                let tex = ctx.load_texture(format!("full:{}", path.display()), img, egui::TextureOptions::LINEAR);
                b.apply(move |app| app.worlds_ui.shots.full = Some((path, tex)));
            }
        });
    }

    fn copy_shot(&mut self, path: PathBuf) {
        let b = self.backend.clone();
        self.backend.spawn(async move {
            // Full resolution for the clipboard.
            let img = tokio::task::spawn_blocking(move || decode(&path, u32::MAX)).await.ok().flatten();
            b.apply(move |app| match img {
                Some(img) => {
                    app.backend.ctx().copy_image(img);
                    app.toast(ToastKind::Success, "Screenshot copied to the clipboard");
                }
                None => app.toast(ToastKind::Error, "Could not read the screenshot"),
            });
        });
    }

    fn delete_shot(&mut self, path: &Path, instance: &str) {
        match self.services().safe.trash_file(path) {
            Ok(()) => self.toast(ToastKind::Success, "Screenshot moved to the recycle bin"),
            Err(e) => self.toast(ToastKind::Error, e.to_string()),
        }
        self.refresh_shots(instance);
    }
}

enum Act {
    View(Option<usize>),
    Copy(PathBuf),
    Open(PathBuf),
    Folder,
    AskDelete(PathBuf),
    Delete(PathBuf),
    CancelDelete,
}

pub fn show(app: &mut McApp, ui: &mut Ui, instance: &str) {
    let pal = app.pal;
    // New screenshots (taken while playing) appear by themselves.
    let dir = app.services().paths.instance_dir(instance).join("screenshots");
    let now = Instant::now();
    let st = &mut app.worlds_ui.shots;
    if st.watch.is_none_or(|(_, t)| now.duration_since(t) > Duration::from_secs(2)) || st.loaded_for.as_deref() != Some(instance) {
        let sig = crate::views::mods::folder_fingerprint(&dir);
        let changed = st.watch.is_none_or(|(old, _)| old != sig) || st.loaded_for.as_deref() != Some(instance);
        st.watch = Some((sig, now));
        if changed {
            app.refresh_shots(instance);
        }
    }
    ui.ctx().request_repaint_after(Duration::from_secs(2));
    let mut acts = Vec::new();
    let st = &app.worlds_ui.shots;

    ui.horizontal(|ui| {
        let total: u64 = st.shots.iter().map(|s| s.size).sum();
        ui.label(widgets::dim(format!("{} screenshot(s) · {} · press F2 in game to take one", st.shots.len(), human_size(total)), &pal));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("📂 Open folder").clicked() {
                acts.push(Act::Folder);
            }
        });
    });
    ui.add_space(6.0);

    if st.shots.is_empty() {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("No screenshots yet").strong());
            ui.label(widgets::dim("Press F2 while playing. Screenshots of this instance show up here by themselves.", &pal));
        });
    } else {
        egui::ScrollArea::vertical().id_salt("shots_grid").auto_shrink([false, false]).show(ui, |ui| {
            let w = 220.0_f32;
            let cols = ((ui.available_width() + 12.0) / (w + 12.0)).floor().max(1.0) as usize;
            let w = (ui.available_width() - 12.0 * (cols as f32 - 1.0)) / cols as f32 - 1.0;
            let h = w * 9.0 / 16.0;
            egui::Grid::new("shots").num_columns(cols).spacing([12.0, 12.0]).show(ui, |ui| {
                for (i, s) in st.shots.iter().enumerate() {
                    ui.vertical(|ui| {
                        ui.set_width(w);
                        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
                        ui.painter().rect_filled(rect, 8.0, pal.panel_hi);
                        match st.thumbs.get(&s.path) {
                            Some(Thumb::Ready(t)) => {
                                let sz = t.size_vec2();
                                let (ta, ra) = (sz.x / sz.y, rect.width() / rect.height());
                                // cover-fit
                                let uv = if ta > ra {
                                    let f = ra / ta;
                                    egui::Rect::from_min_max(egui::pos2((1.0 - f) / 2.0, 0.0), egui::pos2((1.0 + f) / 2.0, 1.0))
                                } else {
                                    let f = ta / ra;
                                    egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - f) / 2.0), egui::pos2(1.0, (1.0 + f) / 2.0))
                                };
                                ui.painter().image(t.id(), rect, uv, Color32::WHITE);
                            }
                            Some(Thumb::Failed) => {
                                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "✖", egui::FontId::proportional(20.0), pal.dim);
                            }
                            _ => {
                                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(20.0), pal.dim);
                            }
                        }
                        if resp.hovered() {
                            ui.painter().rect_stroke(rect, 8.0, egui::Stroke::new(2.0_f32, pal.accent), egui::StrokeKind::Inside);
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            acts.push(Act::View(Some(i)));
                        }
                        ui.label(widgets::dim(s.taken.format("%d %b %Y, %H:%M").to_string(), &pal));
                    });
                    if i % cols == cols - 1 {
                        ui.end_row();
                    }
                }
            });
        });
    }

    // Viewer.
    if let Some(i) = st.viewing {
        if let Some(s) = st.shots.get(i).cloned() {
            let n = st.shots.len();
            let tex = st.full.as_ref().filter(|(p, _)| *p == s.path).map(|(_, t)| t.clone());
            let thumb = match st.thumbs.get(&s.path) {
                Some(Thumb::Ready(t)) => Some(t.clone()),
                _ => None,
            };
            let mut open = true;
            egui::Window::new(&s.name)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    let avail = ui.ctx().screen_rect().size() * egui::vec2(0.78, 0.68);
                    // The thumbnail stands in until the big picture loads.
                    if let Some(t) = tex.as_ref().or(thumb.as_ref()) {
                        let sz = t.size_vec2();
                        let scale = (avail.x / sz.x).min(avail.y / sz.y);
                        ui.image((t.id(), sz * scale));
                    } else {
                        ui.spinner();
                    }
                    ui.label(widgets::dim(format!("{} · {}", s.taken.format("%d %b %Y, %H:%M:%S"), human_size(s.size)), &pal));
                    ui.horizontal(|ui| {
                        if ui.add_enabled(i > 0, egui::Button::new("◀ Newer")).clicked() {
                            acts.push(Act::View(Some(i - 1)));
                        }
                        ui.label(format!("{} / {n}", i + 1));
                        if ui.add_enabled(i + 1 < n, egui::Button::new("Older ▶")).clicked() {
                            acts.push(Act::View(Some(i + 1)));
                        }
                        ui.separator();
                        if widgets::accent_button(ui, &pal, "📋 Copy").on_hover_text("Copy the picture to the clipboard").clicked() {
                            acts.push(Act::Copy(s.path.clone()));
                        }
                        if ui.button("🖼 Open").on_hover_text("Open in your picture viewer").clicked() {
                            acts.push(Act::Open(s.path.clone()));
                        }
                        if ui.button(RichText::new("🗑 Delete").color(pal.danger)).clicked() {
                            acts.push(Act::AskDelete(s.path.clone()));
                        }
                    });
                    let keys = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
                    if keys.0 && i > 0 {
                        acts.push(Act::View(Some(i - 1)));
                    }
                    if keys.1 && i + 1 < n {
                        acts.push(Act::View(Some(i + 1)));
                    }
                });
            if !open {
                acts.push(Act::View(None));
            }
            if tex.is_none() {
                app.load_full(s.path.clone());
            }
        }
    }
    if let Some(p) = app.worlds_ui.shots.confirm_delete.clone() {
        egui::Window::new("Delete screenshot?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                ui.label(format!("Move {} to the recycle bin?", p.file_name().unwrap_or_default().to_string_lossy()));
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("🗑 Delete").color(pal.danger)).clicked() {
                        acts.push(Act::Delete(p.clone()));
                    }
                    if ui.button("Cancel").clicked() {
                        acts.push(Act::CancelDelete);
                    }
                });
            });
    }

    for a in acts {
        match a {
            Act::View(v) => app.worlds_ui.shots.viewing = v,
            Act::Copy(p) => app.copy_shot(p),
            Act::Open(p) => {
                if let Err(e) = open::that_detached(&p) {
                    app.toast(ToastKind::Error, format!("Cannot open {}: {e}", p.display()));
                }
            }
            Act::Folder => open_path(app, &dir),
            Act::AskDelete(p) => app.worlds_ui.shots.confirm_delete = Some(p),
            Act::Delete(p) => {
                app.worlds_ui.shots.confirm_delete = None;
                app.delete_shot(&p, instance);
            }
            Act::CancelDelete => app.worlds_ui.shots.confirm_delete = None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_pictures_newest_first() {
        let d = tempfile::tempdir().unwrap();
        let s = d.path().join("screenshots");
        std::fs::create_dir_all(&s).unwrap();
        let png = |p: &Path| image::RgbaImage::new(64, 36).save(p).unwrap();
        png(&s.join("2026-01-02_10.00.00.png"));
        std::thread::sleep(std::time::Duration::from_millis(20));
        // written later, but taken earlier: the name decides
        png(&s.join("2026-01-01_10.00.00.png"));
        std::fs::write(s.join("notes.txt"), b"x").unwrap();
        let list = list_shots(d.path());
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].name, "2026-01-02_10.00.00.png");
        let img = decode(&list[0].path, 32).unwrap();
        assert_eq!(img.size, [32, 18]);
        assert!(list_shots(&d.path().join("nope")).is_empty());
        assert_eq!(taken_from_name("2026-01-02_10.00.00_2.png").unwrap().format("%d %H").to_string(), "02 10");
        assert!(taken_from_name("my picture.png").is_none());
    }
}
