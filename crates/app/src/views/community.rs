//! Community game modes in the setup windows (experimental): the mode
//! cards (greyed out when nothing compatible exists for the version and
//! target), and the chosen plugin, mod or data pack with why it was picked,
//! the other results and a search by name. The searching and installing is
//! `mclaunch_loaders::community`.

use std::collections::BTreeMap;

use eframe::egui::{self, RichText, Ui};
use mclaunch_loaders::community::{self, Candidate, Found, Special, Target};
use mclaunch_loaders::Loaders;

use crate::app::McApp;
use crate::theme::Palette;
use crate::views::setup;
use crate::widgets;

/// Which window the state lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Server,
    Instance,
}

#[derive(Debug, Clone, Default)]
pub struct CommunityState {
    /// `(mc, target)` the availability is for.
    avail_for: Option<(String, String)>,
    /// `None`: still checking.
    pub avail: BTreeMap<Special, Option<Result<usize, String>>>,
    /// The chosen community mode (instead of a plain game mode).
    pub special: Option<Special>,
    /// `(mode, mc, target, query)` the results are for.
    search_for: Option<(Special, String, String, String)>,
    /// `None`: searching.
    pub found: Option<Result<Found, String>>,
    /// Index of the chosen result.
    pub chosen: usize,
    pub query: String,
    /// Search by name (submitted).
    pub name_query: String,
    /// Servers: also make a client instance with the mods players need.
    pub client_instance: bool,
    /// Bring the chosen panel into view (after a pick, or when results come).
    pub scroll_to: bool,
}

impl CommunityState {
    /// The chosen result, if the search is done.
    pub fn candidate(&self) -> Option<&Candidate> {
        match &self.found {
            Some(Ok(f)) => f.candidates.get(self.chosen),
            _ => None,
        }
    }

    /// Why Create can't go on with the community mode (or `None`).
    pub fn problem(&self, target: Option<&Target>, mc: &str, offline: bool) -> Option<String> {
        let mode = self.special?;
        let Some(target) = target else {
            return Some(format!("{} isn't available for this setup", mode.label()));
        };
        match &self.found {
            None => Some(format!("Still looking for {} content…", mode.label())),
            Some(Err(e)) => Some(e.clone()),
            Some(Ok(f)) if f.candidates.is_empty() => Some(community::nothing_found(mode, target, mc, offline)),
            Some(Ok(_)) => None,
        }
    }
}

fn key(t: &Target) -> String {
    format!("{t:?}")
}

fn state_mut(app: &mut McApp, which: Which) -> Option<&mut CommunityState> {
    match which {
        Which::Server => app.servers_ui.new_dialog.as_mut().map(|d| &mut d.community),
        Which::Instance => app.instance_dialog.as_mut().and_then(|d| d.setup.as_mut()).map(|s| &mut s.community),
    }
}

/// Start the quick checks (which modes have anything) and the search for the
/// chosen mode when what they depend on changed.
pub fn poll(app: &mut McApp, which: Which, target: Option<Target>, mc: &str) {
    let Some(target) = target else { return };
    if mc.is_empty() {
        return;
    }
    let key_now = (mc.to_string(), key(&target));
    let curseforge = app.config.curseforge_key();
    let Some(st) = state_mut(app, which) else { return };
    if st.avail_for.as_ref() != Some(&key_now) {
        st.avail_for = Some(key_now.clone());
        st.avail = Special::ALL.iter().map(|m| (*m, None)).collect();
        for mode in Special::ALL {
            let (t, mc2, k2) = (target.clone(), mc.to_string(), key_now.clone());
            let loaders = Loaders::new(app.services().installer());
            let b = app.backend.clone();
            app.backend.spawn(async move {
                let res = community::availability(&loaders, mode, &t, &mc2).await;
                b.apply(move |app| {
                    if let Some(st) = state_mut(app, which) {
                        if st.avail_for.as_ref() == Some(&k2) {
                            st.avail.insert(mode, Some(res));
                        }
                    }
                });
            });
        }
    }
    let Some(st) = state_mut(app, which) else { return };
    let Some(mode) = st.special else { return };
    let want = (mode, mc.to_string(), key(&target), st.name_query.clone());
    if st.search_for.as_ref() == Some(&want) {
        return;
    }
    st.search_for = Some(want.clone());
    st.found = None;
    st.chosen = 0;
    let query = (!want.3.trim().is_empty()).then(|| want.3.clone());
    let loaders = Loaders::new(app.services().installer());
    let b = app.backend.clone();
    let mc = mc.to_string();
    app.backend.spawn(async move {
        let res = community::find(&loaders, curseforge.as_deref(), mode, &target, &mc, query.as_deref())
            .await
            .map_err(|e| e.to_string());
        b.apply(move |app| {
            if let Some(st) = state_mut(app, which) {
                if st.search_for.as_ref() == Some(&want) {
                    st.found = Some(res);
                    st.scroll_to = true;
                }
            }
        });
    });
}

/// The community mode cards. Returns true when one was picked.
pub fn mode_cards(ui: &mut Ui, pal: &Palette, st: &mut CommunityState, target: Option<&Target>, servers: bool, columns: usize) -> bool {
    let mut picked = false;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Community modes").strong());
        widgets::badge(ui, "EXPERIMENTAL", pal.warn)
            .on_hover_text("Uses the most complete plugin, mod or data pack the community publishes for the mode, matched to your version. Downloaded from Modrinth (and CurseForge with a key) when you create.");
    });
    let what = target.map(|t| t.noun()).unwrap_or("content");
    ui.label(widgets::dim(format!("The most complete {what} for each mode, from Modrinth{}.", ""), pal));
    let width = (ui.available_width() - 8.0 * (columns as f32 - 1.0)) / columns as f32;
    for row in Special::ALL.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for m in row {
                let why: Option<String> = if target.is_none() {
                    Some("Community modes need Vanilla, Fabric, Forge or NeoForge here".into())
                } else if m.servers_only() && !servers {
                    Some("For servers only (it needs other players)".into())
                } else {
                    match st.avail.get(m) {
                        Some(Some(Ok(_))) => None,
                        Some(Some(Err(e))) => Some(e.clone()),
                        _ => Some("Checking Modrinth…".into()),
                    }
                };
                let text = match (&why, st.avail.get(m)) {
                    (None, Some(Some(Ok(n)))) => format!("{} ({n} found)", m.description()),
                    (Some(w), _) => w.clone(),
                    _ => m.description().to_string(),
                };
                if setup::card(ui, pal, width, m.icon(), m.label(), &text, st.special == Some(*m), why.as_deref()) {
                    st.special = Some(*m);
                    st.name_query.clear();
                    st.query.clear();
                    st.scroll_to = true;
                    picked = true;
                }
            }
        });
        ui.add_space(6.0);
    }
    picked
}

/// The chosen content: the best match and why, the others, search by name.
pub fn chosen_panel(ui: &mut Ui, pal: &Palette, st: &mut CommunityState, target: Option<&Target>, mc: &str, servers: bool, offline: bool) {
    let Some(mode) = st.special else { return };
    let Some(target) = target else { return };
    let scroll = std::mem::take(&mut st.scroll_to);
    let shown = ui.scope(|ui| widgets::card(ui, pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} {}: {}", mode.icon(), mode.label(), target.noun())).strong());
            ui.label(widgets::dim(format!("for Minecraft {mc}"), pal));
        });
        match &st.found {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(widgets::dim(format!("Finding the most complete {} for {}…", target.noun(), mode.label()), pal));
                });
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("✖ {e}")).color(pal.danger));
            }
            Some(Ok(f)) if f.candidates.is_empty() => {
                ui.label(RichText::new(format!("✖ {}", community::nothing_found(mode, target, mc, offline))).color(pal.danger));
            }
            Some(Ok(f)) => {
                let i = st.chosen.min(f.candidates.len() - 1);
                let c = &f.candidates[i];
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(if i == 0 { "★ Best match:" } else { "Chosen:" }).color(pal.accent).strong());
                    ui.hyperlink_to(RichText::new(&c.title).strong(), &c.page);
                    ui.label(widgets::dim(format!("by {}", c.author), pal));
                });
                let v = c.version.as_ref();
                let pre = v.is_some_and(|v| !v.release);
                ui.label(widgets::dim(
                    format!(
                        "{} downloads · updated {} · version {}{} · {}",
                        crate::views::mods::downloads_label(c.downloads),
                        c.updated.get(..10).unwrap_or(&c.updated),
                        v.map(|v| v.file.version.as_str()).unwrap_or("?"),
                        if pre { " (beta)" } else { "" },
                        c.source.label()
                    ),
                    pal,
                ));
                ui.label(format!("Why: {}", c.why()));
                if !c.description.is_empty() {
                    ui.add(egui::Label::new(widgets::dim(&c.description, pal)).wrap());
                }
                if servers && matches!(target, Target::Mod { .. }) && c.client_side == "required" {
                    ui.label(RichText::new(format!("⚠ Players need {} too, with the same loader.", c.title)).color(pal.warn));
                    ui.checkbox(&mut st.client_instance, "Also make a matching client instance with it");
                }
                if f.candidates.len() > 1 {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Other results").strong());
                    let mut pick = None;
                    for (k, o) in f.candidates.iter().enumerate() {
                        ui.horizontal(|ui| {
                            if ui.radio(k == i, "").clicked() || ui.selectable_label(k == i, &o.title).clicked() {
                                pick = Some(k);
                            }
                            ui.label(widgets::dim(
                                format!("{} · {} · score {}", crate::views::mods::downloads_label(o.downloads), o.updated.get(..10).unwrap_or(""), o.score()),
                                pal,
                            ))
                            .on_hover_text(o.why());
                        });
                    }
                    if let Some(k) = pick {
                        st.chosen = k;
                    }
                }
                for n in &f.notes {
                    ui.label(widgets::dim(n, pal));
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label("Search by name");
            let r = ui.add(egui::TextEdit::singleline(&mut st.query).desired_width(220.0));
            let go = ui.button("🔍").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if go {
                st.name_query = st.query.trim().to_string();
            }
            if !st.name_query.is_empty() && ui.small_button("Best matches").clicked() {
                st.name_query.clear();
                st.query.clear();
            }
        });
    }));
    if scroll {
        ui.scroll_to_rect(shown.response.rect, Some(egui::Align::Min));
    }
}
