//! Pieces shared by the server and instance setup windows: the Guided /
//! Advanced switch, the step header, game mode cards and the EULA box.

use eframe::egui::{self, RichText, Ui};
use mclaunch_server::presets::GameMode;

use crate::theme::Palette;
use crate::widgets;

pub const EULA_URL: &str = "https://aka.ms/MinecraftEULA";

/// "✨ Guided | 🛠 Advanced". Returns true when it changed.
pub fn mode_switch(ui: &mut Ui, pal: &Palette, advanced: &mut bool) -> bool {
    let before = *advanced;
    ui.horizontal(|ui| {
        ui.selectable_value(advanced, false, RichText::new("✨ Guided").strong())
            .on_hover_text("A few simple questions, one at a time");
        ui.selectable_value(advanced, true, RichText::new("🛠 Advanced").strong())
            .on_hover_text("Every setting on one page, for more complex setups");
        ui.add_space(8.0);
        ui.label(widgets::dim(if *advanced { "All settings" } else { "Step by step" }, pal));
    });
    ui.separator();
    before != *advanced
}

/// "Step 2 of 4 · Game mode" with a progress bar.
pub fn step_header(ui: &mut Ui, pal: &Palette, step: usize, total: usize, title: &str, subtitle: &str) {
    ui.horizontal(|ui| {
        ui.label(widgets::dim(format!("Step {} of {total}", step + 1), pal));
        let w = 160.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 6.0), egui::Sense::hover());
        ui.painter().rect_filled(rect, 3.0, pal.panel_hi);
        let mut done = rect;
        done.set_width(w * (step + 1) as f32 / total as f32);
        ui.painter().rect_filled(done, 3.0, pal.accent);
    });
    ui.add_space(4.0);
    ui.label(RichText::new(title).size(18.0).strong());
    if !subtitle.is_empty() {
        ui.label(widgets::dim(subtitle, pal));
    }
    ui.add_space(8.0);
}

/// A clickable card: icon, title, text; `selected` draws it highlighted.
/// `disabled` greys it out with the reason on hover.
#[allow(clippy::too_many_arguments)]
pub fn card(ui: &mut Ui, pal: &Palette, width: f32, icon: &str, title: &str, text: &str, selected: bool, disabled: Option<&str>) -> bool {
    let fill = if selected { pal.accent.gamma_multiply(0.25) } else { pal.panel_hi };
    let stroke = if selected { egui::Stroke::new(1.5_f32, pal.accent) } else { egui::Stroke::NONE };
    let inner = egui::Frame::new()
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(width - 16.0);
            ui.set_min_height(64.0);
            ui.add_enabled_ui(disabled.is_none(), |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(icon).size(20.0));
                        ui.label(RichText::new(title).strong());
                    });
                    ui.add(egui::Label::new(widgets::dim(text, pal)).wrap());
                });
            });
        });
    let resp = ui.interact(inner.response.rect, ui.id().with(("setup_card", title)), egui::Sense::click());
    let resp = match disabled {
        Some(why) => resp.on_hover_text(why),
        None => resp.on_hover_cursor(egui::CursorIcon::PointingHand),
    };
    disabled.is_none() && resp.clicked()
}

/// Cards for the game modes, `columns` per row. `release_time` greys out
/// modes the version can't do. With `none`, a first card "No world" (for
/// instances) is offered and `None` means it.
/// Returns true when a card was clicked. With `active` false (a community
/// mode is chosen instead), no card is highlighted.
#[allow(clippy::too_many_arguments)]
pub fn mode_cards(
    ui: &mut Ui,
    pal: &Palette,
    selected: &mut Option<GameMode>,
    release_time: &str,
    none: Option<(&str, &str)>,
    columns: usize,
    active: bool,
) -> bool {
    let mut clicked = false;
    let width = (ui.available_width() - 8.0 * (columns as f32 - 1.0)) / columns as f32;
    let mut items: Vec<Option<GameMode>> = Vec::new();
    if none.is_some() {
        items.push(None);
    }
    items.extend(GameMode::ALL.iter().copied().map(Some));
    for row in items.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for m in row {
                let (icon, title, text, why) = match m {
                    None => {
                        let (t, d) = none.unwrap_or(("", ""));
                        ("✖", t.to_string(), d.to_string(), None)
                    }
                    Some(m) => (m.icon(), m.label().to_string(), m.description().to_string(), m.available(release_time).err()),
                };
                if card(ui, pal, width, icon, &title, &text, active && *selected == *m, why.as_deref()) {
                    *selected = *m;
                    clicked = true;
                }
            }
        });
        ui.add_space(6.0);
    }
    clicked
}

/// "I accept the Minecraft EULA" with a link to it.
pub fn eula_box(ui: &mut Ui, pal: &Palette, accepted: &mut bool, why: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(accepted, "I accept the");
        ui.hyperlink_to("Minecraft EULA", EULA_URL);
    });
    ui.label(widgets::dim(why, pal));
}

/// A Minecraft version's release time from the version list ("" if unknown).
pub fn release_time(app: &crate::app::McApp, mc: &str) -> String {
    app.manifest
        .as_ref()
        .and_then(|m| m.get(mc))
        .map(|e| e.release_time.clone())
        .unwrap_or_default()
}
