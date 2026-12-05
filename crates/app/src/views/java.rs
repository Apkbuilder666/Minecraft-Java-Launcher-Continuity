//! Java: detected runtimes from `java/*.zip|*.tar.gz` (and the system).

use eframe::egui::{self, Align, Layout, RichText, Ui};
use mclaunch_download::temurin;
use mclaunch_java::RuntimeSource;

use crate::app::McApp;
use crate::views::settings::open_path;
use crate::widgets;

pub fn show(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let mut rescan = false;
    let mut open_dir = false;
    ui.horizontal(|ui| {
        widgets::pixel_heading(ui, "Java", 16.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if app.java_scanning {
                ui.spinner();
            } else if ui
                .button("⟳ Rescan")
                .on_hover_text("Re-hash every archive (SHA-256) and re-detect versions")
                .clicked()
            {
                rescan = true;
            }
            if ui.button("📂 Open java/ folder").clicked() {
                open_dir = true;
            }
        });
    });
    ui.add_space(6.0);
    ui.label(widgets::dim(
        "Drop JDK or JRE archives (.zip / .tar.gz) into the java/ folder, e.g. java/8.zip, java/17.zip, java/21.zip, java/25.zip. \
         Each archive is SHA-256 hashed, extracted once to java/.extracted/, and its real version is detected by running it.",
        &pal,
    ));
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("java_scroll_1").auto_shrink([false, false]).show(ui, |ui| {
        temurin_card(app, ui);
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            if app.java.is_empty() {
                ui.label(if app.java_scanning {
                    "Scanning…"
                } else {
                    "No Java runtimes found yet. Drop a JDK zip into java/ and press Rescan."
                });
                return;
            }
            egui::Grid::new("java_table")
                .num_columns(7)
                .striped(true)
                .spacing([18.0, 8.0])
                .show(ui, |ui| {
                    for h in ["Source", "Version", "Major", "Vendor", "Arch", "SHA-256", "Path"] {
                        ui.label(RichText::new(h).color(pal.dim).strong());
                    }
                    ui.end_row();
                    for rt in &app.java {
                        match &rt.source {
                            RuntimeSource::Archive { file_name, .. } => {
                                if temurin::is_temurin_archive(file_name) {
                                    ui.label(format!("☕ {file_name}"))
                                        .on_hover_text("Installed by mclaunch from Adoptium (Eclipse Temurin)");
                                } else {
                                    ui.label(format!("📦 {file_name}"));
                                }
                            }
                            RuntimeSource::System { origin } => {
                                ui.label(widgets::dim(format!("🖥 system ({origin})"), &pal));
                            }
                            RuntimeSource::Manual => {
                                ui.label("manual");
                            }
                        }
                        ui.label(RichText::new(&rt.info.version).strong());
                        widgets::badge(ui, format!("Java {}", rt.info.major), pal.accent);
                        ui.label(&rt.info.vendor);
                        ui.label(&rt.info.arch);
                        ui.label(widgets::mono(rt.sha256_short().unwrap_or("—")));
                        ui.add(egui::Label::new(widgets::mono(rt.java_bin.display().to_string())).truncate())
                            .on_hover_text(rt.java_bin.display().to_string());
                        ui.end_row();
                    }
                });
        });
        if !app.java_errors.is_empty() {
            ui.add_space(10.0);
            widgets::card(ui, &pal, |ui| {
                ui.label(RichText::new("⚠ Archives that could not be used").color(pal.warn).strong());
                for e in &app.java_errors {
                    ui.label(format!("{}: {}", e.file_name, e.message));
                }
            });
        }
        ui.add_space(10.0);
        widgets::card(ui, &pal, |ui| {
            ui.label(RichText::new("Which Java does each version need?").strong());
            ui.label(widgets::dim(
                "From the version's own JSON (javaVersion.majorVersion). Fallback: ≤1.16.5 → 8, 1.17 → 16, 1.18–1.20.4 → 17, 1.20.5+ → 21, newer → whatever the JSON says (26.x → 25).",
                &pal,
            ));
            let mut sys = app.config.use_system_java;
            if ui.checkbox(&mut sys, "Also use Java from JAVA_HOME / PATH").changed() {
                app.config.use_system_java = sys;
                app.save_config();
                rescan = true;
            }
        });
    });

    if rescan {
        app.rescan_java(true);
    }
    if open_dir {
        let dir = app.services().paths.java_dir();
        open_path(app, &dir);
    }
}

/// One-click Eclipse Temurin installs for this computer's architecture.
fn temurin_card(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    app.ensure_temurin_releases();
    let mut install: Option<u32> = None;
    widgets::card(ui, &pal, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("☕ Install Java (Eclipse Temurin)").strong());
            widgets::badge(ui, temurin::host_label(), pal.accent);
        });
        ui.label(widgets::dim(
            "Downloads the right build for this computer from Adoptium, checks its SHA-256, saves it into java/ and sets it up. \
             Minecraft ≤1.16.5 uses Java 8, 1.17–1.20.4 Java 17, 1.20.5+ Java 21, 26.x Java 25.",
            &pal,
        ));
        ui.add_space(6.0);
        let offline = app.config.offline_mode;
        let have = |major: u32| {
            app.java.iter().any(|r| {
                r.info.major == major
                    && matches!(&r.source, RuntimeSource::Archive { file_name, .. } if temurin::is_temurin_archive(file_name))
            })
        };
        ui.horizontal_wrapped(|ui| {
            for major in [8u32, 17, 21, 25] {
                let busy = app.java_installing.contains(&major);
                let installed = have(major);
                let text = if busy {
                    format!("⏳ Java {major}…")
                } else if installed {
                    format!("✔ Java {major}")
                } else {
                    format!("⬇ Java {major}")
                };
                let resp = ui
                    .add_enabled(!busy && !offline, egui::Button::new(RichText::new(text).size(15.0)).min_size(egui::vec2(110.0, 32.0)))
                    .on_hover_text(if installed {
                        format!("Temurin {major} is installed. Click to update it to the newest {major} build.")
                    } else {
                        format!("Download and install Temurin {major}")
                    });
                if resp.clicked() {
                    install = Some(major);
                }
            }
            ui.separator();
            let options: Vec<u32> = app
                .temurin_releases
                .as_ref()
                .map(|r| r.available_releases.clone())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| vec![8, 11, 16, 17, 21, 25]);
            let lts: Vec<u32> = app
                .temurin_releases
                .as_ref()
                .map(|r| r.available_lts_releases.clone())
                .unwrap_or_default();
            let label = |m: u32| if lts.contains(&m) { format!("Java {m} (LTS)") } else { format!("Java {m}") };
            egui::ComboBox::from_id_salt("temurin_pick")
                .selected_text(label(app.temurin_pick))
                .show_ui(ui, |ui| {
                    for m in options.iter().rev() {
                        ui.selectable_value(&mut app.temurin_pick, *m, label(*m));
                    }
                });
            let pick = app.temurin_pick;
            if ui
                .add_enabled(!offline && !app.java_installing.contains(&pick), egui::Button::new("⬇ Install"))
                .clicked()
            {
                install = Some(pick);
            }
        });
        if offline {
            ui.label(RichText::new("Offline mode is on: Java can't be downloaded.").color(pal.warn));
        }
        ui.add_space(4.0);
        let mut auto = app.config.auto_install_java;
        if ui
            .checkbox(&mut auto, "Install the Java a version needs automatically when I press Play")
            .changed()
        {
            app.config.auto_install_java = auto;
            app.save_config();
        }
    });
    if let Some(major) = install {
        app.install_temurin(major);
    }
}
