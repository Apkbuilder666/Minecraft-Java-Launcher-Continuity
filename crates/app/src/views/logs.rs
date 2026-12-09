//! Logs: live game output with level colours, filtering, copy/export and a
//! crash-report highlighter.

use eframe::egui::{self, Align, Color32, Layout, RichText, Ui};
use mclaunch_launch::{Level, LogLine};

use crate::app::{McApp, ToastKind};
use crate::widgets;

pub struct LogUi {
    pub filter: String,
    pub min_level: Level,
    pub follow: bool,
    pub jump_to_crash: bool,
    /// Height of the log view last frame (to know where "the end" is).
    view_h: f32,
}

impl Default for LogUi {
    fn default() -> Self {
        Self {
            filter: String::new(),
            min_level: Level::Info,
            follow: true,
            jump_to_crash: false,
            view_h: 0.0,
        }
    }
}

fn level_color(pal: &crate::theme::Palette, line: &LogLine) -> Color32 {
    if line.thread.as_deref() == Some("mclaunch") {
        return pal.accent;
    }
    match line.level {
        Level::Trace | Level::Debug => pal.dim,
        Level::Info => pal.text,
        Level::Warn => pal.warn,
        Level::Error | Level::Fatal => pal.danger,
    }
}

pub fn show(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut copy = false;
    let mut export = false;
    let mut clear = false;
    let mut open_report = None;

    ui.horizontal(|ui| {
        widgets::pixel_heading(ui, "Logs", 16.0);
        if let Some(g) = &app.game {
            widgets::badge(
                ui,
                format!("▶ {} ({}) running", g.instance, g.version),
                pal.accent,
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button("🗑 Clear").clicked() {
                clear = true;
            }
            if ui.button("💾 Export").clicked() {
                export = true;
            }
            if ui.button("📋 Copy").clicked() {
                copy = true;
            }
        });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.log_ui.filter)
                .hint_text("🔍 filter")
                .desired_width(220.0),
        );
        egui::ComboBox::from_id_salt("min_level")
            .selected_text(format!("{}+", app.log_ui.min_level.label()))
            .show_ui(ui, |ui| {
                for l in [Level::Debug, Level::Info, Level::Warn, Level::Error] {
                    ui.selectable_value(&mut app.log_ui.min_level, l, format!("{}+", l.label()));
                }
            });
        ui.checkbox(&mut app.log_ui.follow, "Follow")
            .on_hover_text("Keep the newest line in view. Scrolling up turns it off; tick it again to jump back to the end (and the left edge).");
        ui.label(widgets::dim(format!("{} lines", app.game_log.len()), &pal));
    });
    ui.add_space(6.0);

    // Crash highlighter
    if let Some(crash) = app.last_crash.clone() {
        egui::Frame::new()
            .fill(pal.danger.gamma_multiply(0.15))
            .stroke(egui::Stroke::new(1.0_f32, pal.danger))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(format!(
                        "💥 {} crashed{}",
                        crash.instance,
                        crash
                            .code
                            .map(|c| format!(" (exit code {c})"))
                            .unwrap_or_default()
                    ))
                    .color(pal.danger)
                    .strong(),
                );
                ui.label(&crash.summary);
                for hint in &crash.hints {
                    ui.label(RichText::new(format!("💡 {hint}")).color(pal.warn));
                }
                if let Some(report) = &crash.report {
                    ui.horizontal(|ui| {
                        ui.label(widgets::mono(report.display().to_string()));
                        if ui.button("Open crash report").clicked() {
                            open_report = Some(report.clone());
                        }
                    });
                }
            });
        ui.add_space(6.0);
    }

    let jump = std::mem::take(&mut app.log_ui.jump_to_crash);
    let filter = app.log_ui.filter.to_lowercase();
    let min = app.log_ui.min_level;
    let lines: Vec<&LogLine> = app
        .game_log
        .iter()
        .filter(|l| {
            l.level >= min || l.thread.as_deref() == Some("mclaunch") || l.is_crash_marker()
        })
        .filter(|l| filter.is_empty() || l.text.to_lowercase().contains(&filter))
        .collect();
    let crash_row = lines.iter().position(|l| l.is_crash_marker());
    let font = egui::FontId::monospace(12.5);

    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            // The rows must be measured with the font they are drawn in, or
            // the scroll maths drift and "the end" is never reached.
            let row_h = ui.fonts(|f| f.row_height(&font));
            let row_with_spacing = row_h + ui.spacing().item_spacing.y;
            let view_h = if app.log_ui.view_h > 0.0 { app.log_ui.view_h } else { ui.available_height() };
            // Largest valid offset: the last line at the bottom of the view.
            // Asking for more than this made egui draw no rows at all.
            let end = (lines.len() as f32 * row_with_spacing - view_h).max(0.0);
            // Scrolling up with the wheel/trackpad stops following. Only a
            // real wheel event counts: the smooth-scroll animation that runs
            // on for a few frames used to switch Follow off again right
            // after it was ticked.
            let scrolled_up = ui.rect_contains_pointer(ui.max_rect())
                && ui.input(|i| i.raw_scroll_delta.y > 0.5);
            if scrolled_up && app.log_ui.follow {
                app.log_ui.follow = false;
            }
            let follow = app.log_ui.follow && !jump;
            let mut area = egui::ScrollArea::both()
                .id_salt("logs_scroll_1")
                .auto_shrink([false, false]);
            if follow {
                // Back to the left edge too: after a sideways trackpad
                // scroll, short lines sat off-screen and the log looked empty.
                area = area.vertical_scroll_offset(end).horizontal_scroll_offset(0.0);
            }
            if jump {
                if let Some(row) = crash_row {
                    area = area.vertical_scroll_offset((row as f32 * row_with_spacing - 40.0).clamp(0.0, end));
                }
            }
            let out = area.show_rows(ui, row_h, lines.len(), |ui, range| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for line in &lines[range] {
                    let text = RichText::new(line.display())
                        .font(font.clone())
                        .color(level_color(&pal, line));
                    if line.is_crash_marker() {
                        ui.label(text.background_color(pal.danger.gamma_multiply(0.25)));
                    } else {
                        ui.label(text);
                    }
                }
            });
            app.log_ui.view_h = out.inner_rect.height();
            // Dragging the scrollbar away from the end also stops following
            // (only a drag by the user: new lines never switch it off).
            let at_end = out.state.offset.y + out.inner_rect.height() >= out.content_size.y - row_h * 2.0;
            let dragging = ui.input(|i| i.pointer.primary_down())
                && ui.rect_contains_pointer(out.inner_rect.expand(12.0));
            if follow && dragging && !at_end && !lines.is_empty() {
                app.log_ui.follow = false;
            }
            if lines.is_empty() {
                ui.label(widgets::dim(
                    "Game output appears here when you press Play.",
                    &pal,
                ));
            }
        });

    if copy {
        let text: String = app.game_log.iter().map(|l| l.display() + "\n").collect();
        ui.ctx().copy_text(text);
        app.toast(ToastKind::Success, "Log copied to the clipboard");
    }
    if export {
        let name = format!(
            "game-{}-{}.log",
            app.game
                .as_ref()
                .map(|g| g.instance.clone())
                .or_else(|| app.config.selected_instance.clone())
                .unwrap_or_else(|| "log".into())
                .replace([' ', '/', '\\'], "_"),
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = app.services().paths.logs_dir().join(name);
        let text: String = app.game_log.iter().map(|l| l.display() + "\n").collect();
        match app.services().safe.create_new(&path, text.as_bytes()) {
            Ok(()) => app.toast(ToastKind::Success, format!("Saved {}", path.display())),
            Err(e) => app.toast(ToastKind::Error, format!("Export failed: {e}")),
        }
    }
    if clear {
        app.game_log.clear();
        app.last_crash = None;
    }
    if let Some(p) = open_report {
        if let Err(e) = open::that_detached(&p) {
            app.toast(
                ToastKind::Error,
                format!("Cannot open {}: {e}", p.display()),
            );
        }
    }
}
