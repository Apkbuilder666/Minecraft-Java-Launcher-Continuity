//! Game options window: video settings, key bindings and resource pack
//! order of an instance, edited in its `options.txt`.

use eframe::egui::{self, RichText, Ui};

use crate::app::{McApp, ToastKind};
use crate::gameoptions::{self as go, Input, OptionsFile};
use crate::widgets;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Video,
    Controls,
    Packs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Pack {
    /// As stored in `resourcePacks` (`file/X.zip`, `programmer_art`).
    id: String,
    label: String,
}

pub struct Session {
    pub instance: String,
    pub tab: Tab,
    /// `None`: the instance has no options.txt yet.
    file: Option<OptionsFile>,
    pub(crate) dirty: bool,
    /// Binding being changed (waiting for a key).
    capturing: Option<String>,
    capture_mods: egui::Modifiers,
    /// Packs on, highest priority first.
    enabled: Vec<Pack>,
    available: Vec<Pack>,
    /// `file/` ids (1.13+) or plain file names (1.6 – 1.12).
    file_ids: bool,
    /// Texture packs (before 1.6) are not handled here.
    packs_supported: bool,
    /// Kept as they are when saving: built-in "vanilla" (bottom) and the
    /// launcher's own skin pack (top).
    keep_bottom: Vec<String>,
    keep_top: Vec<String>,
}

#[derive(Default)]
pub struct GameOptionsUi {
    pub session: Option<Session>,
    dev_checked: bool,
}

fn pack_label(id: &str) -> String {
    match id {
        "vanilla" => "Default".into(),
        "programmer_art" => "Programmer Art".into(),
        "high_contrast" => "High Contrast".into(),
        "fabric" => "Fabric mods".into(),
        "mod_resources" => "Mod resources".into(),
        other => other.strip_prefix("file/").unwrap_or(other).to_string(),
    }
}

/// `1.13+` uses `file/` ids; `None` for versions before resource packs (1.6).
fn pack_style(mc: &str) -> Option<bool> {
    let mut it = mc.split(['.', '-', ' ']);
    let major: u32 = it.next()?.parse().ok()?;
    let minor: u32 = it.next()?.parse().ok()?;
    match major {
        1 if minor < 6 => None,
        1 => Some(minor >= 13),
        _ => Some(true),
    }
}

/// Resource packs in the instance folder (zips and folders with pack.mcmeta).
fn packs_on_disk(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir.join("resourcepacks"))
        .map(|rd| {
            rd.flatten()
                .filter(|e| {
                    let p = e.path();
                    (p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
                        || (p.is_dir() && p.join("pack.mcmeta").is_file())
                })
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with(crate::skinpack::PACK_PREFIX))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|n| n.to_lowercase());
    v
}

/// The `resourcePacks` list to store: lowest priority first, so Default
/// ("vanilla") first, then the packs bottom to top, then the launcher's own
/// skin pack, which stays on top.
fn stored_list(keep_bottom: &[String], file_ids: bool, enabled_top_first: &[Pack], keep_top: &[String]) -> Vec<String> {
    let mut list = keep_bottom.to_vec();
    if file_ids && list.is_empty() {
        list.push("vanilla".into());
    }
    list.extend(enabled_top_first.iter().rev().map(|p| p.id.clone()));
    list.extend(keep_top.iter().cloned());
    list
}

impl McApp {
    pub fn open_game_options(&mut self, instance: &str, tab: Tab) {
        let Some(inst) = self.instances.iter().find(|i| i.name == instance).cloned() else { return };
        let dir = self.services().paths.instance_dir(instance);
        let file = std::fs::read_to_string(dir.join("options.txt")).ok().map(|t| OptionsFile::parse(&t));
        let stored = file.as_ref().map(|f| f.resource_packs()).unwrap_or_default();
        let style = pack_style(&inst.mc_version);
        let file_ids = stored.iter().any(|p| p.starts_with("file/") || p == "vanilla") || style.unwrap_or(true);
        let ours = |p: &str| p.trim_start_matches("file/").starts_with(crate::skinpack::PACK_PREFIX);
        let keep_bottom: Vec<String> = stored.iter().filter(|p| *p == "vanilla").cloned().collect();
        let keep_top: Vec<String> = stored.iter().filter(|p| ours(p)).cloned().collect();
        let on_disk = packs_on_disk(&dir);
        let id_for = |n: &str| if file_ids { format!("file/{n}") } else { n.to_string() };
        // highest priority first: the stored list reversed
        let enabled: Vec<Pack> = stored
            .iter()
            .rev()
            .filter(|p| *p != "vanilla" && !ours(p))
            .map(|p| Pack { id: p.clone(), label: pack_label(p) })
            .collect();
        let available: Vec<Pack> = on_disk
            .iter()
            .map(|n| id_for(n))
            .filter(|id| !enabled.iter().any(|e| &e.id == id))
            .map(|id| Pack { label: pack_label(&id), id })
            .collect();
        self.game_options.session = Some(Session {
            instance: instance.to_string(),
            tab,
            file,
            dirty: false,
            capturing: None,
            capture_mods: egui::Modifiers::NONE,
            enabled,
            available,
            file_ids,
            packs_supported: style.is_some(),
            keep_bottom,
            keep_top,
        });
    }

    fn save_game_options(&mut self) {
        let Some(s) = self.game_options.session.as_mut() else { return };
        let Some(file) = s.file.as_mut() else { return };
        if s.packs_supported {
            file.set_resource_packs(&stored_list(&s.keep_bottom, s.file_ids, &s.enabled, &s.keep_top));
        }
        let text = file.to_text();
        let path = self.backend.services.paths.instance_dir(&s.instance).join("options.txt");
        match self.backend.services.safe.write(&path, text.as_bytes()) {
            Ok(()) => {
                s.dirty = false;
                self.toast(ToastKind::Success, "Game options saved");
            }
            Err(e) => self.toast(ToastKind::Error, format!("Could not save options.txt: {e}")),
        }
    }
}

pub fn window(app: &mut McApp, ctx: &egui::Context) {
    // developer aid (screenshots): MCLAUNCH_GAME_OPTIONS=video|controls|packs
    if !app.game_options.dev_checked {
        if let (Ok(t), Some(inst)) = (std::env::var("MCLAUNCH_GAME_OPTIONS"), app.selected_instance().map(|i| i.name.clone())) {
            app.game_options.dev_checked = true;
            let tab = match t.as_str() {
                "controls" => Tab::Controls,
                "packs" => Tab::Packs,
                _ => Tab::Video,
            };
            app.open_game_options(&inst, tab);
        }
    }
    let pal = app.pal;
    let Some(s) = app.game_options.session.as_mut() else { return };
    let running = app.game.as_ref().is_some_and(|g| g.instance == s.instance);
    let mut open = true;
    let mut save = false;
    let mut revert = false;
    egui::Window::new(format!("Game options · {}", s.instance))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(600.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut s.tab, Tab::Video, "🖥 Video");
                ui.selectable_value(&mut s.tab, Tab::Controls, "⌨ Controls");
                ui.selectable_value(&mut s.tab, Tab::Packs, "🎨 Resource packs");
            });
            ui.separator();
            if running {
                ui.label(RichText::new("⚠ Close the game first: Minecraft writes options.txt when it closes and would undo these changes.").color(pal.warn));
                ui.add_space(4.0);
            }
            let Some(file) = s.file.as_mut() else {
                ui.label(RichText::new("No options file yet").strong());
                ui.label(widgets::dim("Start this instance once, then close it: Minecraft creates options.txt with all of its settings.", &pal));
                return;
            };
            ui.add_enabled_ui(!running, |ui| {
                egui::ScrollArea::vertical().max_height(400.0).auto_shrink([false, true]).show(ui, |ui| match s.tab {
                    Tab::Video => s.dirty |= video(ui, &pal, file),
                    Tab::Controls => {
                        s.dirty |= controls(ui, &pal, file, &mut s.capturing, &mut s.capture_mods);
                    }
                    Tab::Packs => {
                        if s.packs_supported {
                            s.dirty |= packs(ui, &pal, &mut s.enabled, &mut s.available);
                        } else {
                            ui.label(widgets::dim("This Minecraft version uses texture packs (before 1.6): choose one in game.", &pal));
                        }
                    }
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.add_enabled(s.dirty && !running, widgets::accent_button_widget(&pal, "💾 Save")).clicked() {
                    save = true;
                }
                if ui.add_enabled(s.dirty, egui::Button::new("Revert")).clicked() {
                    revert = true;
                }
                ui.label(widgets::dim("Saved to options.txt; used the next time the game starts.", &pal));
            });
        });
    if save {
        app.save_game_options();
    }
    if revert {
        let (inst, tab) = app.game_options.session.as_ref().map(|s| (s.instance.clone(), s.tab)).expect("open");
        app.open_game_options(&inst, tab);
    }
    if !open {
        app.game_options.session = None;
    }
}

fn row(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> bool) -> bool {
    let mut changed = false;
    ui.label(label);
    ui.horizontal(|ui| changed = add(ui));
    ui.end_row();
    changed
}

/// Field of view, render distance, GUI scale, frame limit, brightness,
/// fullscreen: whichever this version has.
fn video(ui: &mut Ui, pal: &crate::theme::Palette, f: &mut OptionsFile) -> bool {
    let mut changed = false;
    egui::Grid::new("video_opts").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
        if let Some(raw) = f.get("fov").map(str::to_string) {
            if let Some(mut deg) = go::fov_degrees(&raw) {
                changed |= row(ui, "Field of view", |ui| {
                    let r = ui.add(egui::Slider::new(&mut deg, 30.0..=110.0).step_by(1.0).suffix("°").custom_formatter(|v, _| {
                        match v as i32 {
                            70 => "70 (Normal)".into(),
                            110 => "110 (Quake Pro)".into(),
                            n => n.to_string(),
                        }
                    }));
                    if r.changed() {
                        f.set("fov", &go::fov_stored(&raw, deg));
                    }
                    r.changed()
                });
            }
        }
        let int_row = |ui: &mut Ui, f: &mut OptionsFile, key: &str, label: &str, range: std::ops::RangeInclusive<i32>, suffix: &str| -> bool {
            let Some(mut v) = f.get(key).and_then(|v| v.trim().parse::<i32>().ok()) else { return false };
            row(ui, label, |ui| {
                let r = ui.add(egui::Slider::new(&mut v, range).suffix(suffix));
                if r.changed() {
                    f.set(key, &v.to_string());
                }
                r.changed()
            })
        };
        changed |= int_row(ui, f, "renderDistance", "Render distance", 2..=32, " chunks");
        changed |= int_row(ui, f, "simulationDistance", "Simulation distance", 5..=32, " chunks");
        if let Some(mut g) = f.get("guiScale").and_then(|v| v.trim().parse::<i32>().ok()) {
            changed |= row(ui, "GUI scale", |ui| {
                let mut c = false;
                for (v, l) in [(0, "Auto"), (1, "1"), (2, "2"), (3, "3"), (4, "4")] {
                    if ui.selectable_value(&mut g, v, l).changed() {
                        f.set("guiScale", &g.to_string());
                        c = true;
                    }
                }
                c
            });
        }
        if let Some(mut fps) = f.get("maxFps").and_then(|v| v.trim().parse::<i32>().ok()) {
            changed |= row(ui, "Max framerate", |ui| {
                let r = ui.add(egui::Slider::new(&mut fps, 10..=260).step_by(10.0).custom_formatter(|v, _| {
                    if v >= 260.0 { "Unlimited".into() } else { format!("{v:.0} fps") }
                }));
                if r.changed() {
                    f.set("maxFps", &fps.to_string());
                }
                r.changed()
            });
        }
        if let Some(mut gamma) = f.get("gamma").and_then(|v| v.trim().parse::<f32>().ok()) {
            changed |= row(ui, "Brightness", |ui| {
                gamma = gamma.clamp(0.0, 1.0);
                let r = ui.add(egui::Slider::new(&mut gamma, 0.0..=1.0).custom_formatter(|v, _| match (v * 100.0).round() as i32 {
                    0 => "Moody".into(),
                    100 => "Bright".into(),
                    n => format!("{n}%"),
                }));
                if r.changed() {
                    f.set("gamma", &format!("{gamma:.2}"));
                }
                r.changed()
            });
        }
        for (key, label) in [("fullscreen", "Fullscreen"), ("enableVsync", "VSync"), ("entityShadows", "Entity shadows"), ("bobView", "View bobbing")] {
            if let Some(v) = f.get(key).map(|v| v.trim() == "true") {
                let mut on = v;
                changed |= row(ui, label, |ui| {
                    let r = widgets::toggle(ui, pal, &mut on);
                    if r.changed() {
                        f.set(key, if on { "true" } else { "false" });
                    }
                    r.changed()
                });
            }
        }
    });
    changed
}

fn controls(
    ui: &mut Ui,
    pal: &crate::theme::Palette,
    f: &mut OptionsFile,
    capturing: &mut Option<String>,
    capture_mods: &mut egui::Modifiers,
) -> bool {
    let bindings = f.key_bindings();
    if bindings.is_empty() {
        ui.label(widgets::dim("This options file has no key bindings.", pal));
        return false;
    }
    let modern = go::modern_keys(&bindings);
    let mut changed = false;

    // Waiting for a key: take the next key or modifier pressed.
    if let Some(id) = capturing.clone() {
        let (events, mods) = ui.input(|i| (i.events.clone(), i.modifiers));
        let mut got: Option<Input> = None;
        let mut cancel = false;
        for e in events {
            if let egui::Event::Key { key, pressed: true, .. } = e {
                if key == egui::Key::Escape {
                    cancel = true;
                } else {
                    got = Some(Input::Key(key));
                }
            }
        }
        if got.is_none() {
            for (i, (now, before)) in [(mods.shift, capture_mods.shift), (mods.ctrl, capture_mods.ctrl), (mods.alt, capture_mods.alt)].into_iter().enumerate() {
                if now && !before {
                    got = Some(Input::Modifier(i));
                }
            }
        }
        *capture_mods = mods;
        if cancel {
            *capturing = None;
        } else if let Some(v) = got.and_then(|g| go::stored_value(&g, modern)) {
            f.set(&format!("key_{id}"), &v);
            *capturing = None;
            changed = true;
        }
        ui.ctx().request_repaint();
    }

    // The same key on two bindings is shown in orange.
    let mut counts = std::collections::HashMap::new();
    for (_, v) in &bindings {
        *counts.entry(v.clone()).or_insert(0) += 1;
    }
    ui.label(widgets::dim("Click a binding, then press the new key (Esc cancels). 🖱 binds a mouse button.", pal));
    ui.add_space(4.0);
    egui::Grid::new("keys").num_columns(3).striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
        for (id, v) in &bindings {
            ui.label(go::binding_label(id)).on_hover_text(id);
            let waiting = capturing.as_deref() == Some(id.as_str());
            let unbound = v == "key.keyboard.unknown" || v == "0";
            let text = if waiting { "> press a key <".to_string() } else { go::value_label(v) };
            let mut rt = RichText::new(text);
            if !waiting && !unbound && counts.get(v).copied().unwrap_or(0) > 1 {
                rt = rt.color(pal.warn);
            }
            if ui.add_sized([170.0, 24.0], egui::SelectableLabel::new(waiting, rt)).clicked() {
                *capturing = if waiting { None } else { Some(id.clone()) };
                *capture_mods = ui.input(|i| i.modifiers);
            }
            ui.horizontal(|ui| {
                ui.menu_button("🖱", |ui| {
                    for b in [egui::PointerButton::Primary, egui::PointerButton::Secondary, egui::PointerButton::Middle, egui::PointerButton::Extra1, egui::PointerButton::Extra2] {
                        if let Some(val) = go::stored_value(&Input::Mouse(b), modern) {
                            if ui.button(go::value_label(&val)).clicked() {
                                f.set(&format!("key_{id}"), &val);
                                changed = true;
                                ui.close_menu();
                            }
                        }
                    }
                });
                if ui.small_button("✖").on_hover_text("Unbind").clicked() {
                    f.set(&format!("key_{id}"), if modern { "key.keyboard.unknown" } else { "0" });
                    changed = true;
                }
            });
            ui.end_row();
        }
    });
    changed
}

/// Two lists: packs that are on (drag to reorder; top wins) and the
/// packs in the folder that are off.
fn packs(ui: &mut Ui, pal: &crate::theme::Palette, enabled: &mut Vec<Pack>, available: &mut Vec<Pack>) -> bool {
    let mut changed = false;
    let mut moved: Option<(usize, usize)> = None;
    let mut turn_off: Option<usize> = None;
    let mut turn_on: Option<usize> = None;
    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        widgets::section(ui, pal, "On", "Top wins. Drag to reorder.");
        let n = enabled.len();
        for (i, p) in enabled.iter().enumerate() {
            let id = egui::Id::new(("pack_row", &p.id));
            let row = ui.dnd_drag_source(id, i, |ui| {
                egui::Frame::new()
                    .fill(pal.panel_hi)
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(8, 4))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(widgets::dim("☰", pal));
                            ui.add(egui::Label::new(&p.label).truncate()).on_hover_text(&p.id);
                        });
                    });
            });
            let r = row.response;
            if let Some(from) = r.dnd_release_payload::<usize>() {
                moved = Some((*from, i));
            }
            if r.dnd_hover_payload::<usize>().is_some() {
                ui.painter().hline(r.rect.x_range(), r.rect.top(), egui::Stroke::new(2.0_f32, pal.accent));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if ui.add_enabled(i > 0, egui::Button::new("⬆").small()).clicked() {
                    moved = Some((i, i - 1));
                }
                if ui.add_enabled(i + 1 < n, egui::Button::new("⬇").small()).clicked() {
                    moved = Some((i, i + 1));
                }
                if ui.small_button("Turn off ➡").clicked() {
                    turn_off = Some(i);
                }
            });
            ui.add_space(2.0);
        }
        ui.add_enabled_ui(false, |ui| {
            egui::Frame::new()
                .fill(pal.panel)
                .corner_radius(egui::CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label("Default (Minecraft's own textures)");
                });
        });

        let ui = &mut cols[1];
        widgets::section(ui, pal, "Off", "Packs in this instance's resourcepacks folder.");
        if available.is_empty() {
            ui.label(widgets::dim("Nothing else here. Add packs in Browse → Resource packs.", pal));
        }
        for (i, p) in available.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.small_button("⬅ Turn on").clicked() {
                    turn_on = Some(i);
                }
                ui.add(egui::Label::new(&p.label).truncate()).on_hover_text(&p.id);
            });
        }
    });
    if let Some((from, to)) = moved {
        if from != to && from < enabled.len() {
            let p = enabled.remove(from);
            enabled.insert(to.min(enabled.len()), p);
            changed = true;
        }
    }
    if let Some(i) = turn_off {
        let p = enabled.remove(i);
        available.push(p);
        available.sort_by_key(|p| p.label.to_lowercase());
        changed = true;
    }
    if let Some(i) = turn_on {
        // newly turned on packs go to the top, as in game
        enabled.insert(0, available.remove(i));
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_styles() {
        assert_eq!(pack_style("1.21.1"), Some(true));
        assert_eq!(pack_style("1.13"), Some(true));
        assert_eq!(pack_style("1.12.2"), Some(false));
        assert_eq!(pack_style("1.6.4"), Some(false));
        assert_eq!(pack_style("1.5.2"), None);
        assert_eq!(pack_style("26.1"), Some(true));
        assert_eq!(pack_label("file/Faithful 32x.zip"), "Faithful 32x.zip");
        assert_eq!(pack_label("programmer_art"), "Programmer Art");
        let p = |id: &str| Pack { id: id.into(), label: pack_label(id) };
        let top_first = [p("file/Fresh.zip"), p("file/Bare.zip")];
        assert_eq!(
            stored_list(&["vanilla".into()], true, &top_first, &["file/mclaunch-skin-x.zip".into()]),
            ["vanilla", "file/Bare.zip", "file/Fresh.zip", "file/mclaunch-skin-x.zip"]
        );
        // 1.6 – 1.12: plain names and no "vanilla" entry
        assert_eq!(stored_list(&[], false, &[p("A.zip"), p("B.zip")], &[]), ["B.zip", "A.zip"]);
    }
}
