//! Settings: theme, downloads, offline mode, defaults.

use std::sync::atomic::Ordering;

use eframe::egui::{self, Ui};
use mclaunch_core::config::Theme;

use crate::app::McApp;
use crate::widgets;

pub fn show(app: &mut McApp, ui: &mut Ui, ctx: &egui::Context) {
    let pal = app.pal;
    use crate::views::settings_tabs::{self as tabs, SettingsTab};
    ui.horizontal(|ui| {
        widgets::pixel_heading(ui, "Settings", 16.0);
        ui.add_space(16.0);
        let t = &mut app.settings_ui.tab;
        ui.selectable_value(t, SettingsTab::General, "⚙ General");
        ui.selectable_value(t, SettingsTab::Storage, "💽 Storage");
        ui.selectable_value(t, SettingsTab::Backup, "💾 Backup & restore");
    });
    ui.add_space(12.0);
    match app.settings_ui.tab {
        SettingsTab::General => {}
        SettingsTab::Storage => {
            egui::ScrollArea::vertical().id_salt("settings_storage").auto_shrink([false, false]).show(ui, |ui| tabs::storage(app, ui));
            return;
        }
        SettingsTab::Backup => {
            egui::ScrollArea::vertical().id_salt("settings_backup").auto_shrink([false, false]).show(ui, |ui| tabs::backup(app, ui));
            return;
        }
    }
    let before = app.config.clone();
    let mut test_key: Option<String> = None;

    egui::ScrollArea::vertical()
        .id_salt("settings_scroll_1").auto_shrink([false, false]).show(ui, |ui| {
        widgets::card(ui, &pal, |ui| {
            ui.heading("Appearance");
            ui.add_space(6.0);
            egui::Grid::new("appearance").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
                ui.label("Theme");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut app.config.theme, Theme::Dark, "🌙 Dark");
                    ui.selectable_value(&mut app.config.theme, Theme::Light, "☀ Light");
                });
                ui.end_row();
                ui.label("Accent colour");
                ui.horizontal(|ui| {
                    let mut rgb = mclaunch_core::config::parse_hex_color(&app.config.accent)
                        .unwrap_or([0x5D, 0xBB, 0x63]);
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        app.config.accent = format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]);
                    }
                    if ui.button("Reset").clicked() {
                        app.config.accent = "#5DBB63".into();
                    }
                });
                ui.end_row();
                ui.label("UI scale");
                ui.add(egui::Slider::new(&mut app.config.ui_scale, 0.75..=2.0).step_by(0.05));
                ui.end_row();
                ui.label("Language");
                egui::ComboBox::from_id_salt("lang")
                    .selected_text("English")
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut app.config.language, "en".to_string(), "English");
                    })
                    .response
                    .on_hover_text("More languages can be added later.");
                ui.end_row();
            });
        });
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            ui.heading("Network");
            ui.add_space(6.0);
            egui::Grid::new("network").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
                ui.label("Offline mode");
                ui.checkbox(
                    &mut app.config.offline_mode,
                    "Never use the network (launch from verified cache only)",
                );
                ui.end_row();
                ui.label("Parallel downloads");
                ui.add(egui::Slider::new(&mut app.config.download_threads, 1..=64));
                ui.end_row();
                ui.label("CurseForge API key");
                ui.horizontal(|ui| {
                    let show_id = egui::Id::new("show_cf_key");
                    let mut show = ui.data(|d| d.get_temp::<bool>(show_id).unwrap_or(false));
                    ui.add(
                        egui::TextEdit::singleline(&mut app.config.curseforge_api_key)
                            .password(!show)
                            .hint_text("optional")
                            .desired_width(260.0),
                    );
                    if ui
                        .selectable_label(show, "👁")
                        .on_hover_text("Show / hide the key")
                        .clicked()
                    {
                        show = !show;
                        ui.data_mut(|d| d.insert_temp(show_id, show));
                    }
                    if ui
                        .add_enabled(app.config.curseforge_key().is_some(), egui::Button::new("Test key"))
                        .clicked()
                    {
                        test_key = app.config.curseforge_key();
                    }
                    if ui.link("Get one").clicked() {
                        let _ = open::that_detached("https://console.curseforge.com/");
                    }
                });
                ui.end_row();
            });
            ui.label(widgets::dim(
                "CurseForge modpacks install without a key. With one, downloads are SHA-1 checked and mods whose authors block other apps are listed for manual download.",
                &pal,
            ));
            ui.add_space(4.0);
            ui.label(widgets::dim(
                "No telemetry. The network is only used for Mojang, mod loader, Modrinth and CurseForge endpoints (and GitHub to look for launcher updates), and only when needed.",
                &pal,
            ));
        });
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            ui.heading("Defaults");
            ui.add_space(6.0);
            egui::Grid::new("defaults").num_columns(2).spacing([24.0, 10.0]).show(ui, |ui| {
                ui.label("When the game starts");
                ui.checkbox(&mut app.config.minimize_on_launch, "Minimize the launcher");
                ui.end_row();
                ui.label("Before a modded instance starts");
                ui.checkbox(
                    &mut app.config.check_mods_before_launch,
                    "Check mods for conflicts and missing dependencies",
                )
                .on_hover_text("Never changes anything by itself: if problems are found, a window shows them with fixes you can click.");
                ui.end_row();
                ui.label("Default memory for new instances");
                ui.add(
                    egui::Slider::new(&mut app.config.default_ram_mb, 1024..=16384)
                        .step_by(256.0)
                        .suffix(" MB"),
                );
                ui.end_row();
            });
        });
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            ui.heading("Launcher updates");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(format!("You have mclaunch v{}", mclaunch_core::LAUNCHER_VERSION));
                if app.update_ui.checking {
                    ui.spinner();
                } else if ui.button("⟳ Check now").clicked() {
                    app.check_launcher_update(false);
                }
                if let Some(r) = &app.update_ui.last_result {
                    ui.label(widgets::dim(r, &pal));
                }
                if app.update_ui.available.is_some() && ui.button("Show update").clicked() {
                    app.update_ui.open = true;
                }
            });
            ui.checkbox(
                &mut app.config.check_launcher_updates,
                "Tell me when a new version is released (checked at startup)",
            );
            if !app.config.skipped_launcher_version.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(widgets::dim(
                        format!("Skipped: v{}", app.config.skipped_launcher_version),
                        &pal,
                    ));
                    if ui.small_button("Undo").clicked() {
                        app.config.skipped_launcher_version.clear();
                    }
                });
            }
            ui.label(widgets::dim(
                "Updates come from the project's GitHub releases. The launcher only asks: nothing is downloaded or replaced until you click Update now.",
                &pal,
            ));
        });
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            ui.heading("Folders");
            ui.add_space(6.0);
            let root = app.services().paths.root.clone();
            ui.label(widgets::mono(root.display().to_string()));
            ui.horizontal(|ui| {
                if ui.button("📂 Open launcher folder").clicked() {
                    open_path(app, &root);
                }
                if ui.button("📜 Open logs folder").clicked() {
                    let logs = app.services().paths.logs_dir();
                    open_path(app, &logs);
                }
            });
        });
    });

    if let Some(key) = test_key {
        let loaders = mclaunch_loaders::Loaders::new(app.services().installer());
        app.backend.job("Testing the CurseForge API key", move |_j| async move {
            let msg = mclaunch_loaders::mods::test_curseforge_key(&loaders, &key).await?;
            Ok(crate::backend::JobDone::msg(msg))
        });
    }

    if app.config != before {
        app.config = std::mem::take(&mut app.config).sanitized();
        let svc = app.services().clone();
        svc.threads
            .store(app.config.download_threads, Ordering::Relaxed);
        svc.http.set_offline(app.config.offline_mode);
        if app.config.theme != before.theme
            || app.config.accent != before.accent
            || app.config.ui_scale != before.ui_scale
        {
            app.apply_theme(ctx);
        }
        if app.config.offline_mode != before.offline_mode && !app.config.offline_mode {
            app.refresh_manifest(false);
        }
        app.save_config();
    }
}

pub fn open_path(app: &mut McApp, path: &std::path::Path) {
    if let Err(e) = std::fs::create_dir_all(path).and_then(|_| open::that_detached(path)) {
        app.toast(
            crate::app::ToastKind::Error,
            format!("Cannot open {}: {e}", path.display()),
        );
    }
}
