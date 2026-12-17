//! ModLoader dependency finder (experimental): a card on the Mods screen
//! of ModLoader instances. It reads the mods' class files to find the
//! classic libraries they need (ModLoaderMP, PlayerAPI, GuiAPI, AudioMod,
//! …), identifies them by checksum, and says where to get what is missing.

use eframe::egui::{self, Align, Layout, RichText, Ui};
use mclaunch_loaders::mldeps::{self, Finding, Status};
use mclaunch_loaders::Loaders;

use crate::app::McApp;
use crate::backend::JobDone;
use crate::widgets;

#[derive(Default)]
pub struct MlDepsUi {
    pub scanning: bool,
    /// Instance, `mods/` fingerprint when scanned, what was found.
    pub results: Option<(String, u64, Vec<Finding>)>,
    pub open: bool,
    /// Dev aid: scan once when the card is first shown.
    auto: bool,
}

impl MlDepsUi {
    pub fn new() -> Self {
        Self { auto: std::env::var("MCLAUNCH_MLDEPS_SCAN").is_ok_and(|v| v == "1"), open: true, ..Default::default() }
    }
}

impl McApp {
    pub(crate) fn scan_modloader_deps(&mut self, instance: String) {
        if self.mods_ui.mldeps.scanning {
            return;
        }
        self.mods_ui.mldeps.scanning = true;
        self.mods_ui.mldeps.open = true;
        let key = self.config.curseforge_key();
        let instance_dir = self.services().paths.instance_dir(&instance);
        self.backend.job("Finding ModLoader dependencies", move |j| async move {
            let loaders = Loaders::new(j.services.installer());
            let fp = folders_fingerprint(&instance_dir);
            let res = mldeps::scan_instance(&loaders, key.as_deref(), &instance_dir).await;
            j.backend.apply(|app| app.mods_ui.mldeps.scanning = false);
            let found = res?;
            let missing: usize = found
                .iter()
                .map(|f| f.needs.iter().filter(|n| n.status == Status::Missing && !n.optional).count())
                .sum();
            let msg = match missing {
                0 => format!("Scanned {} mod(s): nothing missing", found.len()),
                n => format!("Scanned {} mod(s): {n} missing librar{}", found.len(), if n == 1 { "y" } else { "ies" }),
            };
            Ok(JobDone::msg(msg).then(move |app| app.mods_ui.mldeps.results = Some((instance, fp, found))))
        });
    }
}

/// `mods/` and `jarmods/` together: a change in either makes a scan stale.
fn folders_fingerprint(instance_dir: &std::path::Path) -> u64 {
    let a = crate::views::mods::folder_fingerprint(&instance_dir.join("mods"));
    let b = crate::views::mods::folder_fingerprint(&mclaunch_loaders::jarmods::dir(instance_dir));
    a.rotate_left(1) ^ b
}

pub enum Act {
    Scan,
    Url(String),
    /// Move a file from `mods/` to the jar mods list.
    MoveToJarMods(String),
    /// Pick files to add to the jar mods list.
    AddJarMods,
}

/// The card. `instance` is a ModLoader instance.
pub fn card(app: &mut McApp, ui: &mut Ui, instance: &str, acts: &mut Vec<Act>) {
    let pal = app.pal;
    let now_fp = folders_fingerprint(&app.services().paths.instance_dir(instance));
    let st = &mut app.mods_ui.mldeps;
    if st.auto {
        st.auto = false;
        acts.push(Act::Scan);
    }
    let results = st.results.as_ref().filter(|(n, _, _)| n == instance);
    let stale = results.is_some_and(|(_, fp, _)| *fp != now_fp);
    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new("ModLoader dependency finder").strong());
            widgets::badge(ui, "EXPERIMENTAL", pal.warn)
                .on_hover_text("New and still learning: it can miss a library or suggest one a mod doesn't really need. Check the mod's own page too.");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if st.scanning {
                    ui.spinner();
                } else {
                    let label = if results.is_some() { "🔍 Scan again" } else { "🔍 Scan mods" };
                    if ui
                        .button(label)
                        .on_hover_text("Reads every .jar and .zip in mods/ and looks the files up on Modrinth (and CurseForge with your key) by checksum")
                        .clicked()
                    {
                        acts.push(Act::Scan);
                    }
                }
                if results.is_some() {
                    let label = if st.open { "Hide" } else { "Show" };
                    if ui.small_button(label).clicked() {
                        st.open = !st.open;
                    }
                }
            });
        });
        let Some((_, _, found)) = results else {
            ui.label(widgets::dim(
                "Old ModLoader mods don't say what else they need. This reads their class files to spot the classic libraries (ModLoaderMP, PlayerAPI, GuiAPI, AudioMod, ShockAhPI, old Forge) and tells you where to get them.",
                &pal,
            ));
            return;
        };
        let missing: Vec<&str> = {
            let mut v: Vec<&str> = found
                .iter()
                .flat_map(|f| f.needs.iter())
                .filter(|n| n.status == Status::Missing && !n.optional)
                .map(|n| n.library.name)
                .collect();
            v.sort();
            v.dedup();
            v
        };
        ui.horizontal_wrapped(|ui| {
            if missing.is_empty() {
                ui.label(RichText::new("✔").color(pal.accent).strong());
                ui.label(widgets::dim(format!("{} mod(s) scanned, no missing libraries found", found.len()), &pal));
            } else {
                ui.label(RichText::new("✖").color(pal.danger).strong());
                ui.label(RichText::new(format!("Missing: {}", missing.join(", "))).color(pal.danger).strong());
            }
            if stale {
                widgets::badge(ui, "mods changed — scan again", pal.warn);
            }
        });
        if !st.open {
            return;
        }
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("mldeps_scroll")
            .max_height(320.0)
            .show(ui, |ui| {
                for f in found {
                    finding(ui, &pal, f, acts);
                    ui.separator();
                }
            });
    });
    ui.add_space(6.0);
}

fn finding(ui: &mut Ui, pal: &crate::theme::Palette, f: &Finding, acts: &mut Vec<Act>) {
    ui.horizontal_wrapped(|ui| {
        let title = f.identified.as_ref().map(|i| i.title.clone()).unwrap_or_else(|| f.file.clone());
        ui.label(RichText::new(title).strong());
        if let Some(i) = &f.identified {
            let color = if i.source == "Modrinth" { pal.accent } else { pal.warn };
            if widgets::badge(ui, i.source, color)
                .on_hover_text(format!("Recognised by checksum: {} {}\nClick to open its page", i.title, i.version))
                .interact(egui::Sense::click())
                .clicked()
            {
                acts.push(Act::Url(i.url.clone()));
            }
        }
        if f.in_jarmods {
            widgets::badge(ui, "in jar mods", pal.accent)
                .on_hover_text("Merged into the game jar before launch (Jar mods list below)");
        } else if f.jar_mod {
            widgets::badge(ui, "jar mod", pal.warn).on_hover_text(
                "It replaces Minecraft's own classes, so ModLoader can't load it from mods/: it belongs in the Jar mods list, which merges it into the game jar.",
            );
        }
        ui.label(widgets::mono(&f.file).color(pal.dim));
        if f.jar_mod && !f.in_jarmods && ui.small_button("➡ Move to Jar mods").clicked() {
            acts.push(Act::MoveToJarMods(f.file.clone()));
        }
    });
    if f.unreadable {
        ui.label(widgets::dim("Couldn't read this file (not a zip or jar?)", pal));
        return;
    }
    if let Some(w) = f.wrapper.as_ref().filter(|_| !f.jar_mod && !f.in_jarmods) {
        ui.label(
            RichText::new(format!(
                "⚠ Its classes are inside the \"{w}\" folder: ModLoader only reads classes at the top of the file. Put that folder's contents into a new zip in mods/."
            ))
            .color(pal.warn),
        );
    }
    if f.needs.is_empty() {
        ui.label(widgets::dim("Needs nothing beyond ModLoader", pal));
    }
    for n in &f.needs {
        ui.horizontal_wrapped(|ui| {
            let (icon, color, text) = match &n.status {
                Status::Missing if n.optional => ("○", pal.dim, "optional, not installed".to_string()),
                Status::Missing => ("✖", pal.danger, "missing".to_string()),
                Status::Bundled => ("✔", pal.accent, "comes with this mod".to_string()),
                Status::InFolder(file) => ("✔", pal.accent, format!("in {file}")),
                Status::InJarMods(file) => ("✔", pal.accent, format!("in jar mods ({file})")),
            };
            ui.label(RichText::new(icon).color(color).strong());
            ui.label(RichText::new(n.library.name).strong());
            ui.label(RichText::new(text).color(color));
            let why: Vec<&str> =
                n.evidence.iter().map(String::as_str).filter(|e| *e != "comes inside this mod").collect();
            if !why.is_empty() {
                ui.label(widgets::dim(format!("({})", why.join(", ")), pal));
            }
            if n.status == Status::Missing {
                if let Some(slug) = n.library.modrinth {
                    if ui.small_button("Modrinth ↗").on_hover_text(format!("modrinth.com/mod/{slug}")).clicked() {
                        acts.push(Act::Url(format!("https://modrinth.com/mod/{slug}")));
                    }
                }
                let url = n.library.mcarchive_url();
                if ui.small_button("MCArchive ↗").on_hover_text(&url).clicked() {
                    acts.push(Act::Url(url));
                }
                if ui
                    .small_button("Add to jar mods…")
                    .on_hover_text("Pick the downloaded zip or jar: it is added to the Jar mods list and merged into the game jar")
                    .clicked()
                {
                    acts.push(Act::AddJarMods);
                }
            }
        });
    }
    if !f.unknown.is_empty() {
        ui.label(widgets::dim(format!("Also uses: {} (another library?)", f.unknown.join(", ")), pal));
    }
}
