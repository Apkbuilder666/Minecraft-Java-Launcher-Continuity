//! Mod conflict and dependency checker in the UI: the issue list used by
//! the Mods screen, the "problems found" window shown before launch, and
//! the fixes (enable / disable / install / search). Fixes only run when the
//! user clicks them.

use eframe::egui::{self, RichText, Ui};
use mclaunch_loaders::modcheck::{Fix, Issue, Severity};
use mclaunch_loaders::mods::{self, ProjectRef, Source};

use crate::app::{McApp, Screen, ToastKind};
use crate::theme::Palette;
use crate::views::mods::ModsTarget;
use crate::widgets;

/// "Problems found" window before a launch.
pub struct ModCheckDialog {
    pub instance: String,
    pub issues: Vec<Issue>,
}

/// `2 problems, 1 warning`.
pub fn summary(issues: &[Issue]) -> String {
    let p = issues.iter().filter(|i| i.severity == Severity::Problem).count();
    let w = issues.len() - p;
    let part = |n: usize, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    match (p, w) {
        (0, 0) => "No problems found".into(),
        (p, 0) => part(p, "problem"),
        (0, w) => part(w, "warning"),
        (p, w) => format!("{}, {}", part(p, "problem"), part(w, "warning")),
    }
}

/// One card per issue with its fix buttons; clicked fixes go to `out`.
pub fn issue_list(ui: &mut Ui, pal: &Palette, issues: &[Issue], out: &mut Vec<Fix>) {
    for (i, issue) in issues.iter().enumerate() {
        ui.push_id(("mod_issue", i), |ui| {
            let (icon, color) = match issue.severity {
                Severity::Problem => ("✖", pal.danger),
                Severity::Warning => ("⚠", pal.warn),
            };
            ui.horizontal(|ui| {
                ui.label(RichText::new(icon).color(color).strong());
                ui.vertical(|ui| {
                    ui.label(RichText::new(&issue.title).strong());
                    ui.label(widgets::dim(&issue.detail, pal));
                    ui.horizontal_wrapped(|ui| {
                        for (label, fix) in &issue.fixes {
                            if ui.small_button(label).clicked() {
                                out.push(fix.clone());
                            }
                        }
                    });
                });
            });
            ui.add_space(6.0);
        });
    }
}

impl McApp {
    /// Re-run the checker on the Mods screen's list (no disk access).
    pub fn recheck_mods(&mut self) {
        let Some(ModsTarget::Instance(n)) = &self.mods_ui.target else {
            self.mods_ui.issues.clear();
            return;
        };
        let Some(inst) = self.instances.iter().find(|i| &i.name == n) else {
            return;
        };
        let issues = mclaunch_loaders::modcheck::check(&self.mods_ui.installed, inst.loader, &inst.mc_version);
        // New problems open the list by themselves.
        let problems = |v: &[Issue]| v.iter().filter(|i| i.severity == Severity::Problem).count();
        if problems(&issues) > problems(&self.mods_ui.issues) {
            self.mods_ui.issues_open = true;
        }
        self.mods_ui.issues = issues;
    }

    /// Run one fix the user clicked for `instance`'s mods.
    pub fn apply_mod_fix(&mut self, instance: &str, fix: Fix) {
        let target = ModsTarget::Instance(instance.to_string());
        let on_screen = self.mods_ui.target.as_ref() == Some(&target)
            && self.mods_ui.loaded_for.as_ref() == Some(&target);
        match fix {
            // Fix::Enable carries a ".disabled" file, Fix::Disable an enabled one.
            Fix::Disable(file) | Fix::Enable(file) if on_screen => {
                let enable = file.ends_with(".disabled");
                self.set_mod_enabled(file, enable);
            }
            Fix::Disable(file) | Fix::Enable(file) => {
                let enable = file.ends_with(".disabled");
                let svc = self.services().clone();
                let dir = svc.paths.instance_dir(instance);
                match mods::set_enabled(&svc.safe, &dir, &file, enable) {
                    Ok(_) => {
                        let what = if enable { "Enabled" } else { "Disabled" };
                        self.toast(ToastKind::Success, format!("{what} {file}"));
                    }
                    Err(e) => self.toast(ToastKind::Error, e.to_string()),
                }
                if self.mods_ui.target.as_ref() == Some(&target) {
                    self.refresh_mods();
                }
            }
            Fix::Install(slug) => {
                if self.mods_ui.target.as_ref() != Some(&target) {
                    self.mods_ui.target = Some(target);
                    self.refresh_mods();
                }
                self.install_mod(ProjectRef {
                    source: Source::Modrinth,
                    id: slug.clone(),
                    title: slug,
                });
            }
            Fix::Search(query) => {
                if self.mods_ui.target.as_ref() != Some(&target) {
                    self.mods_ui.target = Some(target);
                    self.refresh_mods();
                }
                self.mods_ui.source = Source::Modrinth;
                self.mods_ui.query = query;
                self.mods_ui.searched = false;
                self.content_ui.mods = true;
                self.screen = Screen::Browse;
            }
        }
    }
}

/// The window shown when a launch was paused because of mod problems.
pub fn dialog(app: &mut McApp, ctx: &egui::Context) {
    let Some(d) = &app.mod_check else { return };
    let pal = app.pal;
    let instance = d.instance.clone();
    let mut fixes = Vec::new();
    let (mut launch, mut open_mods, mut close) = (false, false, false);
    let problems = d.issues.iter().any(|i| i.severity == Severity::Problem);
    egui::Window::new("Mod problems found")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.label(format!(
                "{instance}: {}. The game will probably not start or will crash.",
                summary(&d.issues)
            ));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                issue_list(ui, &pal, &d.issues, &mut fixes);
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let label = if problems { "▶ Launch anyway" } else { "▶ Launch" };
                if widgets::accent_button(ui, &pal, label).clicked() {
                    launch = true;
                }
                if ui.button("Open Mods").clicked() {
                    open_mods = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
            ui.label(widgets::dim(
                "You can turn this check off in Settings (Defaults).",
                &pal,
            ));
        });
    for fix in fixes {
        let leaves = matches!(fix, Fix::Search(_));
        if let Some(d) = &mut app.mod_check {
            d.issues.retain(|i| !i.fixes.iter().any(|(_, f)| *f == fix));
        }
        app.apply_mod_fix(&instance, fix);
        if leaves {
            app.mod_check = None;
        }
    }
    if launch {
        app.mod_check = None;
        // "Launch" after every problem was fixed checks again.
        app.launch_instance_with(&instance, !problems);
    } else if open_mods {
        app.mod_check = None;
        app.mods_ui.target = Some(ModsTarget::Instance(instance));
        app.refresh_mods();
        app.screen = Screen::Mods;
    } else if close {
        app.mod_check = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mclaunch_loaders::modcheck::IssueKind;

    fn issue(s: Severity) -> Issue {
        Issue {
            severity: s,
            kind: IssueKind::Duplicate,
            title: String::new(),
            detail: String::new(),
            fixes: Vec::new(),
        }
    }

    #[test]
    fn summaries() {
        assert_eq!(summary(&[]), "No problems found");
        assert_eq!(summary(&[issue(Severity::Problem)]), "1 problem");
        assert_eq!(
            summary(&[issue(Severity::Problem), issue(Severity::Problem), issue(Severity::Warning)]),
            "2 problems, 1 warning"
        );
    }
}
