//! Small reusable widgets.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Margin, Response, RichText, Sense, Stroke, Ui,
    Vec2,
};

use crate::theme::{self, Palette};

/// A rounded panel.
pub fn card<R>(ui: &mut Ui, pal: &Palette, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(pal.panel)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(14))
        .show(ui, add)
        .inner
}

/// A fixed-size area that reacts to clicks anywhere on it while widgets
/// drawn inside (buttons) still get their own clicks. The area's sense is
/// registered first: egui gives a click to the last-registered widget under
/// the pointer, so registering it after the contents would swallow them.
pub fn clickable_area(ui: &mut Ui, size: Vec2, add: impl FnOnce(&mut Ui)) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    add(&mut child);
    resp
}

/// An on/off switch (clearer than a checkbox in striped tables).
pub fn toggle(ui: &mut Ui, pal: &Palette, on: &mut bool) -> Response {
    let size = ui.spacing().interact_size.y * egui::vec2(1.8, 0.9);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let (enabled, value) = (ui.is_enabled(), *on);
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, value, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let radius = 0.5 * rect.height();
        let off = pal.dim.gamma_multiply(0.55);
        let bg = Color32::from_rgb(
            egui::lerp(off.r() as f32..=pal.accent.r() as f32, t) as u8,
            egui::lerp(off.g() as f32..=pal.accent.g() as f32, t) as u8,
            egui::lerp(off.b() as f32..=pal.accent.b() as f32, t) as u8,
        );
        ui.painter().rect_filled(rect, radius, bg);
        let x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), t);
        ui.painter()
            .circle_filled(egui::pos2(x, rect.center().y), radius * 0.72, Color32::WHITE);
    }
    resp
}

/// Small coloured pill (painted directly so it never stretches).
pub fn badge(ui: &mut Ui, text: impl Into<String>, color: Color32) -> Response {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.into(), font, color);
    let pad = Vec2::new(7.0, 2.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, 6.0_f32, color.gamma_multiply(0.18));
        p.rect_stroke(
            rect,
            6.0_f32,
            Stroke::new(1.0_f32, color.gamma_multiply(0.75)),
            egui::StrokeKind::Inside,
        );
        p.galley(rect.min + pad, galley, color);
    }
    resp
}

/// A left-aligned label in a fixed-width slot.
pub fn fixed_label(ui: &mut Ui, width: f32, text: impl Into<RichText>) -> Response {
    ui.allocate_ui_with_layout(
        Vec2::new(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_width(width);
            ui.add(egui::Label::new(text.into()).truncate())
        },
    )
    .inner
}

/// Header in the pixel font.
pub fn pixel_heading(ui: &mut Ui, text: &str, size: f32) -> Response {
    ui.label(RichText::new(text).font(theme::pixel(size)))
}

pub fn accent_button(ui: &mut Ui, pal: &Palette, text: &str) -> Response {
    ui.add(
        egui::Button::new(RichText::new(text).color(pal.accent_text).strong())
            .fill(pal.accent)
            .corner_radius(CornerRadius::same(8)),
    )
}

/// [`accent_button`] as a widget, for `ui.add_enabled`.
pub fn accent_button_widget(pal: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(pal.accent_text).strong())
        .fill(pal.accent)
        .corner_radius(CornerRadius::same(8))
}

/// The big PLAY button.
pub fn play_button(ui: &mut Ui, pal: &Palette, label: &str, enabled: bool) -> Response {
    let size = Vec2::new(280.0_f32.min(ui.available_width()), 64.0);
    let (rect, resp) = ui.allocate_exact_size(
        size,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if ui.is_rect_visible(rect) {
        let base = if enabled { pal.accent } else { pal.panel_hi };
        let fill = if enabled && resp.is_pointer_button_down_on() {
            base.gamma_multiply(0.8)
        } else if enabled && resp.hovered() {
            base.gamma_multiply(1.12)
        } else {
            base
        };
        let painter = ui.painter();
        // A darker "pixel" bottom edge for a blocky look.
        painter.rect_filled(
            rect.translate(Vec2::new(0.0, 4.0)),
            8.0_f32,
            fill.gamma_multiply(0.55),
        );
        painter.rect_filled(rect, 8.0_f32, fill);
        let text_color = if enabled { pal.accent_text } else { pal.dim };
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::pixel(20.0),
            text_color,
        );
    }
    if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    }
}

/// Toggle chip used for filters.
pub fn chip(ui: &mut Ui, pal: &Palette, on: &mut bool, text: &str) -> Response {
    let resp = ui.add(
        egui::Button::new(RichText::new(text).color(if *on { pal.accent_text } else { pal.text }))
            .fill(if *on { pal.accent } else { pal.panel_hi })
            .corner_radius(CornerRadius::same(12)),
    );
    if resp.clicked() {
        *on = !*on;
    }
    resp
}

pub fn dim(text: impl Into<String>, pal: &Palette) -> RichText {
    RichText::new(text.into()).color(pal.dim)
}

pub fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).font(FontId::monospace(12.5))
}

/// Format a duration in seconds as "3h 12m".
pub fn play_time(secs: u64) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

/// "5 minutes ago"-style relative time.
pub fn ago(t: chrono::DateTime<chrono::Utc>) -> String {
    let secs = (chrono::Utc::now() - t).num_seconds().max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// The grass-block logo, drawn from the same pixels as the window icon.
pub fn logo(ui: &mut Ui, px: f32) -> Response {
    let pixels = crate::icon::pixels();
    let side = 16.0 * px;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let painter = ui.painter();
    for (i, [r, g, b, _]) in pixels.iter().enumerate() {
        let (x, y) = ((i % 16) as f32, (i / 16) as f32);
        let min = rect.min + Vec2::new(x * px, y * px);
        painter.rect_filled(
            egui::Rect::from_min_size(min, Vec2::splat(px)),
            0.0_f32,
            Color32::from_rgb(*r, *g, *b),
        );
    }
    resp
}

#[cfg(test)]
mod tests {
    #[test]
    fn play_time() {
        assert_eq!(super::play_time(59), "0m");
        assert_eq!(super::play_time(3 * 3600 + 12 * 60), "3h 12m");
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    /// Run one frame with `events`; returns (area clicked, button clicked,
    /// button rect).
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>) -> (bool, bool, egui::Rect) {
        let mut out = (false, false, egui::Rect::NOTHING);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let area = clickable_area(ui, egui::vec2(200.0, 120.0), |ui| {
                    ui.add_space(60.0);
                    let b = ui.button("Play");
                    out.1 = b.clicked();
                    out.2 = b.rect;
                });
                out.0 = area.clicked();
            });
        });
        out
    }

    fn click(ctx: &egui::Context, pos: egui::Pos2) -> (bool, bool) {
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(ctx, vec![egui::Event::PointerMoved(pos)]);
        frame(ctx, vec![press(true)]);
        let (a, b, _) = frame(ctx, vec![press(false)]);
        (a, b)
    }

    #[test]
    fn buttons_inside_a_clickable_area_get_their_clicks() {
        let ctx = egui::Context::default();
        let (_, _, button) = frame(&ctx, vec![]);
        assert!(button.width() > 0.0);
        assert_eq!(click(&ctx, button.center()), (false, true), "button, not the card");
        let empty = egui::pos2(button.center().x, button.top() - 30.0);
        assert_eq!(click(&ctx, empty), (true, false), "card background");
    }
}

/// A small "label over value" tile, used in stat rows.
pub fn stat_tile(ui: &mut Ui, pal: &Palette, label: &str, value: impl Into<String>, width: f32) -> Response {
    egui::Frame::new()
        .fill(pal.panel_hi)
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(width - 24.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(label.to_uppercase()).size(10.5).color(pal.dim));
                ui.label(RichText::new(value.into()).size(17.0).strong());
            });
        })
        .response
}

/// One "label: value" row inside an `egui::Grid` with two columns.
pub fn info_row(ui: &mut Ui, pal: &Palette, label: &str, value: impl Into<RichText>) {
    ui.label(dim(label, pal));
    ui.label(value.into());
    ui.end_row();
}

/// Section title with an optional dim subtitle, used to split long pages.
pub fn section(ui: &mut Ui, pal: &Palette, title: &str, subtitle: &str) {
    ui.label(RichText::new(title).strong().size(15.0));
    if !subtitle.is_empty() {
        ui.label(dim(subtitle, pal));
    }
    ui.add_space(4.0);
}

/// Decode image bytes into a texture (largest side limited to `max`).
pub fn texture_from_bytes(ctx: &egui::Context, name: &str, bytes: &[u8], max: u32) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > max || img.height() > max {
        img.thumbnail(max, max)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    // Pixel art (world icons, server icons) stays sharp.
    let opts = if max <= 128 { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR };
    Some(ctx.load_texture(name, color, opts))
}

/// A small line chart of the last `span_secs` seconds: `points` are
/// `(seconds ago, value)`. `y_max` fixes the top of the scale (else the
/// largest value); `limit` draws a dashed line (e.g. the memory setting).
#[allow(clippy::too_many_arguments)]
pub fn line_chart(
    ui: &mut Ui,
    pal: &Palette,
    points: &[(f32, f64)],
    span_secs: f32,
    y_max: Option<f64>,
    limit: Option<f64>,
    color: egui::Color32,
    height: f32,
    unit: &str,
) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 6.0, pal.panel_hi);
    let top = y_max
        .unwrap_or_else(|| points.iter().map(|(_, v)| *v).fold(0.0, f64::max).max(limit.unwrap_or(0.0)) * 1.15)
        .max(1.0);
    let plot = rect.shrink2(egui::vec2(6.0, 8.0));
    let to_pos = |ago: f32, v: f64| {
        egui::pos2(
            plot.right() - plot.width() * (ago / span_secs).clamp(0.0, 1.0),
            plot.bottom() - plot.height() * (v / top).clamp(0.0, 1.0) as f32,
        )
    };
    // grid: quarters
    for i in 1..4 {
        let y = plot.bottom() - plot.height() * i as f32 / 4.0;
        p.hline(plot.x_range(), y, egui::Stroke::new(1.0_f32, pal.border.gamma_multiply(0.6)));
    }
    if let Some(l) = limit {
        let y = to_pos(0.0, l).y;
        let mut x = plot.left();
        while x < plot.right() {
            p.hline(egui::Rangef::new(x, (x + 5.0).min(plot.right())), y, egui::Stroke::new(1.0_f32, pal.warn));
            x += 9.0;
        }
    }
    let pts: Vec<egui::Pos2> = points.iter().map(|(a, v)| to_pos(*a, *v)).collect();
    if pts.len() >= 2 {
        // filled area under the line
        let mut fill = pts.clone();
        fill.push(egui::pos2(pts[pts.len() - 1].x, plot.bottom()));
        fill.push(egui::pos2(pts[0].x, plot.bottom()));
        let mut mesh = egui::Mesh::default();
        let base = plot.bottom();
        for w in pts.windows(2) {
            let i = mesh.vertices.len() as u32;
            let c = color.gamma_multiply(0.18);
            mesh.colored_vertex(w[0], c);
            mesh.colored_vertex(w[1], c);
            mesh.colored_vertex(egui::pos2(w[1].x, base), c);
            mesh.colored_vertex(egui::pos2(w[0].x, base), c);
            mesh.add_triangle(i, i + 1, i + 2);
            mesh.add_triangle(i, i + 2, i + 3);
        }
        p.add(egui::Shape::mesh(mesh));
        p.add(egui::Shape::line(pts.clone(), egui::Stroke::new(2.0_f32, color)));
    } else if let Some(pt) = pts.first() {
        p.circle_filled(*pt, 3.0, color);
    } else {
        p.text(rect.center(), egui::Align2::CENTER_CENTER, "waiting for data…", egui::FontId::proportional(12.0), pal.dim);
    }
    p.text(plot.left_top(), egui::Align2::LEFT_TOP, format!("{top:.0}{unit}"), egui::FontId::proportional(10.5), pal.dim);
    if let Some(hover) = resp.hover_pos() {
        // the nearest point under the pointer
        if let Some((i, _)) = pts.iter().enumerate().min_by(|a, b| (a.1.x - hover.x).abs().total_cmp(&(b.1.x - hover.x).abs())) {
            let (ago, v) = points[i];
            p.circle_filled(pts[i], 4.0, color);
            let when = if ago < 60.0 { format!("{ago:.0} s ago") } else { format!("{:.0} min ago", ago / 60.0) };
            resp.on_hover_text(format!("{v:.1}{unit} · {when}"));
        }
    }
}
