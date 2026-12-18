//! The "New server" window: ✨ Guided (software and version → game mode →
//! players → name, memory and the EULA) or 🛠 Advanced (every setting on one
//! page). Game modes (OneBlock, Skyblock, Void, Hardcore, Superflat, …) set
//! `server.properties` and, for the void worlds, add the launcher's data
//! pack to the world before its first start.

use eframe::egui::{self, RichText, Ui};
use mclaunch_core::manifest::VersionType;
use mclaunch_loaders::{LoaderVersion, Loaders};
use mclaunch_loaders::community::{self, Special, Target};
use mclaunch_server::presets::{self, GameMode};
use mclaunch_server::{ServerConfig, ServerKind, ServerProperties};

use crate::app::McApp;
use crate::views::servers::{bool_prop, choice_prop, num_prop, text_prop};
use crate::views::setup;
use crate::widgets;

/// Guided steps.
const STEPS: [&str; 4] = ["Software and version", "Game mode", "Players", "Name and start"];

#[derive(Clone)]
pub struct NewServerDialog {
    pub advanced: bool,
    pub step: usize,
    pub name: String,
    pub kind: ServerKind,
    pub mc: String,
    pub ram_mb: u32,
    pub versions_for: Option<(ServerKind, String)>,
    pub versions: Option<Result<Vec<LoaderVersion>, String>>,
    pub loader_version: Option<String>,
    pub mode: GameMode,
    /// A community mode (OneBlock, Skyblock, …) instead of `mode`.
    pub community: crate::views::community::CommunityState,
    /// Every `server.properties` setting (the mode's are applied on top).
    pub props: ServerProperties,
    pub jvm_args: String,
    pub eula: bool,
    pub start_after: bool,
    pub error: Option<String>,
}

impl NewServerDialog {
    pub fn new(app: &McApp) -> Self {
        let mc = app.manifest.as_ref().map(|m| m.latest.release.clone()).unwrap_or_default();
        let mut d = Self {
            advanced: std::env::var("MCLAUNCH_NEW_SERVER").is_ok_and(|v| v == "advanced"),
            step: std::env::var("MCLAUNCH_NEW_SERVER_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(0),
            name: unique_name(app, "My Server"),
            kind: ServerKind::Paper,
            mc,
            ram_mb: 2048,
            versions_for: None,
            versions: None,
            loader_version: None,
            mode: GameMode::Survival,
            community: Default::default(),
            props: {
                // Minecraft's own defaults for what the advanced form shows
                let mut p = ServerProperties::with_defaults();
                for (k, v) in [
                    ("generate-structures", "true"),
                    ("allow-nether", "true"),
                    ("spawn-monsters", "true"),
                    ("hardcore", "false"),
                    ("simulation-distance", "10"),
                    ("max-world-size", "29999984"),
                    ("op-permission-level", "4"),
                    ("player-idle-timeout", "0"),
                    ("enforce-whitelist", "false"),
                    ("server-ip", ""),
                ] {
                    if p.get(k).is_none() {
                        p.set(k, v);
                    }
                }
                p
            },
            jvm_args: String::new(),
            eula: false,
            start_after: true,
            error: None,
        };
        if let Ok(mc) = std::env::var("MCLAUNCH_NEW_SERVER_MC") {
            d.mc = mc;
        }
        if let Ok(m) = std::env::var("MCLAUNCH_NEW_SERVER_MODE") {
            if let Some(g) = GameMode::ALL.iter().find(|g| g.label().eq_ignore_ascii_case(&m)) {
                d.mode = *g;
            }
            d.community.special = Special::ALL.iter().copied().find(|s| s.label().eq_ignore_ascii_case(&m));
        }
        d
    }

    /// The properties as they will be written: the settings, then the mode.
    pub fn final_props(&self, release_time: &str) -> ServerProperties {
        let mut p = self.props.clone();
        presets::apply(&mut p, self.mode, release_time);
        p
    }
}

/// What a community mode is set up as on this server software.
pub fn target(kind: ServerKind) -> Option<Target> {
    Target::for_server(kind.label())
}

pub fn unique_name(app: &McApp, base: &str) -> String {
    if !app.servers.iter().any(|s| s.name == base) && !app.services().paths.server_dir(base).exists() {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|n| !app.servers.iter().any(|s| &s.name == n) && !app.services().paths.server_dir(n).exists())
        .unwrap_or_else(|| base.to_string())
}

fn kind_text(k: ServerKind) -> &'static str {
    match k {
        ServerKind::Vanilla => "Plain Minecraft from Mojang. Simple, always up to date.",
        ServerKind::Paper => "Fast and stable, runs Bukkit/Spigot plugins. Best for most servers.",
        ServerKind::Purpur => "Paper with many extra settings and gameplay tweaks.",
        ServerKind::Folia => "Paper that uses many CPU cores, for very big servers (some plugins don't work).",
        ServerKind::Spigot => "The classic plugin server, built from source (takes a few minutes).",
        ServerKind::Fabric => "Fabric mods on the server: performance mods and new content.",
        ServerKind::Forge => "Forge mods, for modpacks. Players need the same mods.",
        ServerKind::NeoForge => "NeoForge mods, for newer modpacks. Players need the same mods.",
    }
}

fn kind_icon(k: ServerKind) -> &'static str {
    match k {
        ServerKind::Vanilla => "🌍",
        ServerKind::Paper => "📄",
        ServerKind::Purpur => "💜",
        ServerKind::Folia => "🍃",
        ServerKind::Spigot => "🚰",
        ServerKind::Fabric => "🔗",
        ServerKind::Forge => "⚒",
        ServerKind::NeoForge => "🛠",
    }
}

/// Fetch loader versions (Fabric/Forge/NeoForge) for the chosen version.
fn poll_versions(app: &mut McApp, dlg: &mut NewServerDialog) {
    if !dlg.kind.needs_loader_version() || dlg.mc.is_empty() || dlg.versions_for.as_ref() == Some(&(dlg.kind, dlg.mc.clone())) {
        return;
    }
    dlg.versions_for = Some((dlg.kind, dlg.mc.clone()));
    dlg.versions = None;
    dlg.loader_version = None;
    let Some(software) = dlg.kind.software() else { return };
    let loaders = Loaders::new(app.services().installer());
    let (kind, mc) = (dlg.kind, dlg.mc.clone());
    let b = app.backend.clone();
    app.backend.spawn(async move {
        let res = loaders.versions(software, &mc).await.map(|(v, _)| v).map_err(|e| e.to_string());
        b.apply(move |app| {
            if let Some(d) = &mut app.servers_ui.new_dialog {
                if d.versions_for == Some((kind, mc)) {
                    if let Ok(v) = &res {
                        d.loader_version = v
                            .iter()
                            .find(|x| x.recommended)
                            .or_else(|| v.iter().find(|x| x.stable))
                            .or(v.first())
                            .map(|x| x.version.clone());
                    }
                    d.versions = Some(res);
                }
            }
        });
    });
}

fn version_combo(app: &McApp, ui: &mut Ui, dlg: &mut NewServerDialog) {
    egui::ComboBox::from_id_salt("server_mc")
        .selected_text(&dlg.mc)
        .height(300.0)
        .show_ui(ui, |ui| {
            if let Some(m) = &app.manifest {
                for e in m.versions.iter().filter(|e| e.kind == VersionType::Release) {
                    ui.selectable_value(&mut dlg.mc, e.id.clone(), &e.id);
                }
            }
        });
}

fn loader_combo(ui: &mut Ui, pal: &crate::theme::Palette, dlg: &mut NewServerDialog) {
    match &dlg.versions {
        None => {
            ui.spinner();
        }
        Some(Err(e)) => {
            ui.label(RichText::new(e).color(pal.danger));
        }
        Some(Ok(v)) if v.is_empty() => {
            ui.label(RichText::new(format!("No {} for {}", dlg.kind.label(), dlg.mc)).color(pal.warn));
        }
        Some(Ok(v)) => {
            let mc = dlg.mc.clone();
            let shown = |s: &str| s.strip_prefix(&format!("{mc}-")).unwrap_or(s).to_string();
            let current = dlg.loader_version.clone().unwrap_or_default();
            let mut pick = None;
            egui::ComboBox::from_id_salt("server_loader")
                .selected_text(shown(&current))
                .height(300.0)
                .show_ui(ui, |ui| {
                    for x in v {
                        let label = if x.recommended { format!("{} ★", shown(&x.version)) } else { shown(&x.version) };
                        if ui.selectable_label(current == x.version, label).clicked() {
                            pick = Some(x.version.clone());
                        }
                    }
                });
            if pick.is_some() {
                dlg.loader_version = pick;
            }
        }
    }
}

/// Why the setup can't be created yet (shown on Create).
fn problem(app: &McApp, dlg: &NewServerDialog, release: &str) -> Option<String> {
    if let Err(e) = mclaunch_core::instance::validate_name(&dlg.name) {
        return Some(e);
    }
    if app.services().paths.server_dir(&dlg.name).exists() {
        return Some("A server with that name already exists".into());
    }
    if dlg.mc.is_empty() {
        return Some("Choose a Minecraft version".into());
    }
    if dlg.kind.needs_loader_version() && dlg.loader_version.is_none() {
        return Some(format!("Choose a {} version", dlg.kind.label()));
    }
    if dlg.community.special.is_some() {
        return dlg.community.problem(target(dlg.kind).as_ref(), &dlg.mc, app.config.offline_mode);
    }
    if let Err(e) = dlg.mode.available(release) {
        return Some(e);
    }
    None
}

pub fn window(app: &mut McApp, ctx: &egui::Context) {
    let Some(mut dlg) = app.servers_ui.new_dialog.take() else {
        return;
    };
    let pal = app.pal;
    poll_versions(app, &mut dlg);
    let release = setup::release_time(app, &dlg.mc);
    // the dialog is out of the app while drawn: put it back for the poll
    let (t, mc) = (target(dlg.kind), dlg.mc.clone());
    app.servers_ui.new_dialog = Some(dlg);
    crate::views::community::poll(app, crate::views::community::Which::Server, t, &mc);
    let Some(mut dlg) = app.servers_ui.new_dialog.take() else { return };
    let mut open = true;
    let mut create = false;
    egui::Window::new("New server")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_width(660.0);
            setup::mode_switch(ui, &pal, &mut dlg.advanced);
            if dlg.advanced {
                advanced(app, ui, &mut dlg, &release);
            } else {
                guided(app, ui, &mut dlg, &release);
            }
            if let Some(e) = &dlg.error {
                ui.label(RichText::new(e).color(pal.danger));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let last = dlg.advanced || dlg.step + 1 == STEPS.len();
                if !dlg.advanced && dlg.step > 0 && ui.button("◀ Back").clicked() {
                    dlg.step -= 1;
                    dlg.error = None;
                }
                if last {
                    let ready = dlg.eula;
                    let r = ui.add_enabled(ready, widgets::accent_button_widget(&pal, "✔ Create server"));
                    if r.on_disabled_hover_text("Accept the Minecraft EULA first").clicked() {
                        create = true;
                    }
                } else if widgets::accent_button(ui, &pal, "Next ▶").clicked() {
                    // check what this step decides before going on
                    let err = match dlg.step {
                        0 if dlg.mc.is_empty() => Some("Choose a Minecraft version".to_string()),
                        0 if dlg.kind.needs_loader_version() && dlg.loader_version.is_none() => {
                            Some(format!("Wait for the {} versions, or pick one", dlg.kind.label()))
                        }
                        1 if dlg.community.special.is_some() => {
                            dlg.community.problem(target(dlg.kind).as_ref(), &dlg.mc, app.config.offline_mode)
                        }
                        1 => dlg.mode.available(&release).err(),
                        _ => None,
                    };
                    dlg.error = err;
                    if dlg.error.is_none() {
                        dlg.step += 1;
                    }
                }
            });
        });
    if create {
        if let Some(e) = problem(app, &dlg, &release) {
            dlg.error = Some(e);
            app.servers_ui.new_dialog = Some(dlg);
            return;
        }
        if dlg.community.special.is_some() {
            create_community_server(app, dlg, release);
            return;
        }
        match create_server(app, &dlg, &release, None) {
            Ok(()) => return,
            Err(e) => dlg.error = Some(e),
        }
    }
    if open {
        app.servers_ui.new_dialog = Some(dlg);
    }
}

fn guided(app: &mut McApp, ui: &mut Ui, dlg: &mut NewServerDialog, release: &str) {
    let pal = app.pal;
    let step = dlg.step.min(STEPS.len() - 1);
    match step {
        0 => {
            setup::step_header(ui, &pal, 0, STEPS.len(), "What kind of server?", "You can change plugins and mods later; the software stays.");
            let width = (ui.available_width() - 16.0) / 3.0;
            for row in ServerKind::ALL.chunks(3) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for k in row {
                        let title = if *k == ServerKind::Paper { "Paper ★ recommended".to_string() } else { k.label().to_string() };
                        if setup::card(ui, &pal, width, kind_icon(*k), &title, kind_text(*k), dlg.kind == *k, None) {
                            dlg.kind = *k;
                        }
                    }
                });
                ui.add_space(6.0);
            }
            ui.horizontal(|ui| {
                ui.label("Minecraft version");
                version_combo(app, ui, dlg);
                if dlg.kind.needs_loader_version() {
                    ui.label(format!("{} version", dlg.kind.label()));
                    loader_combo(ui, &pal, dlg);
                }
            });
        }
        1 => {
            setup::step_header(ui, &pal, 1, STEPS.len(), "Pick a game mode", "How the world starts and plays.");
            egui::ScrollArea::vertical().id_salt("server_modes").max_height(420.0).show(ui, |ui| {
                let mut sel = Some(dlg.mode);
                if setup::mode_cards(ui, &pal, &mut sel, release, None, 3, dlg.community.special.is_none()) {
                    if let Some(m) = sel {
                        dlg.mode = m;
                    }
                    dlg.community.special = None;
                }
                ui.add_space(4.0);
                let t = target(dlg.kind);
                crate::views::community::mode_cards(ui, &pal, &mut dlg.community, t.as_ref(), true, 3);
                crate::views::community::chosen_panel(ui, &pal, &mut dlg.community, t.as_ref(), &dlg.mc, true, app.config.offline_mode);
            });
        }
        2 => {
            setup::step_header(ui, &pal, 2, STEPS.len(), "Who plays?", "");
            egui::Grid::new("guided_players").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label("Players at once");
                let mut n: u32 = dlg.props.get("max-players").and_then(|v| v.parse().ok()).unwrap_or(10);
                if ui.add(egui::Slider::new(&mut n, 1..=100)).changed() {
                    dlg.props.set("max-players", &n.to_string());
                }
                ui.end_row();
                ui.label("Players can hurt each other");
                let mut pvp = dlg.props.get("pvp") != Some("false");
                if ui.checkbox(&mut pvp, "PvP").changed() {
                    dlg.props.set("pvp", if pvp { "true" } else { "false" });
                }
                ui.end_row();
                ui.label("Only invited players");
                let mut wl = dlg.props.get("white-list") == Some("true");
                if ui.checkbox(&mut wl, "Whitelist (add names on the Players tab)").changed() {
                    dlg.props.set("white-list", if wl { "true" } else { "false" });
                }
                ui.end_row();
                if !matches!(dlg.mode, GameMode::Hardcore | GameMode::Peaceful) {
                    ui.label("Difficulty");
                    let cur = dlg.props.get("difficulty").unwrap_or("normal").to_string();
                    egui::ComboBox::from_id_salt("guided_difficulty").selected_text(&cur).show_ui(ui, |ui| {
                        for d in ["peaceful", "easy", "normal", "hard"] {
                            if ui.selectable_label(cur == d, d).clicked() {
                                dlg.props.set("difficulty", d);
                            }
                        }
                    });
                    ui.end_row();
                }
                ui.label("Message in the server list");
                let mut motd = dlg.props.get_text("motd").unwrap_or_default();
                if ui.add(egui::TextEdit::singleline(&mut motd).desired_width(300.0)).changed() {
                    dlg.props.set_text("motd", &motd);
                }
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.label(widgets::dim(
                "Local servers let offline profiles join (online-mode=false): anyone who can reach the server can pick any name, so keep it to your network or use the whitelist.",
                &pal,
            ));
        }
        _ => {
            setup::step_header(ui, &pal, 3, STEPS.len(), "Name it and start", "");
            egui::Grid::new("guided_finish").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                ui.label("Name");
                ui.add(egui::TextEdit::singleline(&mut dlg.name).desired_width(300.0));
                ui.end_row();
                ui.label("Memory");
                ui.add(egui::Slider::new(&mut dlg.ram_mb, 1024..=16384).step_by(256.0).suffix(" MB"));
                ui.end_row();
            });
            ui.add_space(6.0);
            widgets::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                let loader = dlg.loader_version.as_deref().map(|v| format!(" ({v})")).unwrap_or_default();
                ui.label(format!("{} {} {}{loader}", kind_icon(dlg.kind), dlg.kind.label(), dlg.mc));
                match (dlg.community.special, dlg.community.candidate()) {
                    (Some(m), Some(c)) => ui.label(format!("{} {} with {} {}", m.icon(), m.label(), c.title, c.version.as_ref().map(|v| v.file.version.as_str()).unwrap_or(""))),
                    _ => ui.label(format!("{} {}", dlg.mode.icon(), dlg.mode.label())),
                };
                ui.label(format!(
                    "👥 up to {} players · PvP {} · whitelist {}",
                    dlg.props.get("max-players").unwrap_or("10"),
                    if dlg.props.get("pvp") == Some("false") { "off" } else { "on" },
                    if dlg.props.get("white-list") == Some("true") { "on" } else { "off" },
                ));
            });
            ui.add_space(6.0);
            setup::eula_box(ui, &pal, &mut dlg.eula, "Minecraft's server only runs once its EULA is accepted.");
            ui.checkbox(&mut dlg.start_after, "Start the server when it's installed");
        }
    }
}

fn advanced(app: &mut McApp, ui: &mut Ui, dlg: &mut NewServerDialog, release: &str) {
    let pal = app.pal;
    egui::ScrollArea::vertical().id_salt("new_server_advanced").max_height(470.0).show(ui, |ui| {
        widgets::section(ui, &pal, "Software", "");
        egui::Grid::new("adv_software").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Name");
            ui.add(egui::TextEdit::singleline(&mut dlg.name).desired_width(300.0));
            ui.end_row();
            ui.label("Software");
            egui::ComboBox::from_id_salt("adv_kind").selected_text(dlg.kind.label()).show_ui(ui, |ui| {
                for k in ServerKind::ALL {
                    ui.selectable_value(&mut dlg.kind, k, k.label());
                }
            });
            ui.end_row();
            ui.label("Minecraft version");
            version_combo(app, ui, dlg);
            ui.end_row();
            if dlg.kind.needs_loader_version() {
                ui.label(format!("{} version", dlg.kind.label()));
                loader_combo(ui, &pal, dlg);
                ui.end_row();
            }
            ui.label("Memory");
            ui.add(egui::Slider::new(&mut dlg.ram_mb, 512..=32768).step_by(256.0).suffix(" MB"));
            ui.end_row();
            ui.label("Extra Java arguments");
            ui.add(
                egui::TextEdit::singleline(&mut dlg.jvm_args)
                    .hint_text("-XX:+UseG1GC …")
                    .desired_width(360.0)
                    .font(egui::TextStyle::Monospace),
            );
            ui.end_row();
            num_prop(ui, &mut dlg.props, "server-port", "Port", 1, 65535);
            text_prop(ui, &mut dlg.props, "server-ip", "Bind to address (empty: all)");
        });
        ui.add_space(6.0);
        widgets::section(ui, &pal, "World", "");
        egui::Grid::new("adv_world").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            ui.label("Game mode");
            let selected = match dlg.community.special {
                Some(s) => format!("{} {} (community)", s.icon(), s.label()),
                None => format!("{} {}", dlg.mode.icon(), dlg.mode.label()),
            };
            let t = target(dlg.kind);
            egui::ComboBox::from_id_salt("adv_mode")
                .selected_text(selected)
                .height(420.0)
                .show_ui(ui, |ui| {
                    ui.label(widgets::dim("Community modes (experimental)", &pal));
                    for sp in Special::ALL {
                        let why = match (t.as_ref(), dlg.community.avail.get(&sp)) {
                            (None, _) => Some("Not for this server software".to_string()),
                            (_, Some(Some(Ok(_)))) => None,
                            (_, Some(Some(Err(e)))) => Some(e.clone()),
                            _ => Some("Checking Modrinth…".to_string()),
                        };
                        let r = ui.add_enabled(
                            why.is_none(),
                            egui::SelectableLabel::new(dlg.community.special == Some(sp), format!("{} {}", sp.icon(), sp.label())),
                        );
                        let r = r.on_hover_text(sp.description());
                        if let Some(w) = why {
                            r.on_disabled_hover_text(w);
                        } else if r.clicked() {
                            dlg.community.special = Some(sp);
                        }
                    }
                    ui.separator();
                    for m in GameMode::ALL {
                        let why = m.available(release).err();
                        let r = ui.add_enabled(why.is_none(), egui::SelectableLabel::new(dlg.mode == m, format!("{} {}", m.icon(), m.label())));
                        let r = r.on_hover_text(m.description());
                        if let Some(w) = why {
                            r.on_disabled_hover_text(w);
                        } else if r.clicked() {
                            dlg.mode = m;
                            dlg.community.special = None;
                        }
                    }
                });
            ui.end_row();
            if dlg.community.special.is_some() {
                ui.label("");
                ui.vertical(|ui| {
                    let t = target(dlg.kind);
                    crate::views::community::chosen_panel(ui, &pal, &mut dlg.community, t.as_ref(), &dlg.mc, true, app.config.offline_mode);
                });
                ui.end_row();
            }
            text_prop(ui, &mut dlg.props, "level-name", "World folder");
            text_prop(ui, &mut dlg.props, "level-seed", "Seed (empty: random)");
            if !matches!(dlg.mode, GameMode::Superflat | GameMode::Amplified | GameMode::LargeBiomes) && !dlg.mode.uses_datapack() {
                text_prop(ui, &mut dlg.props, "level-type", "World type (e.g. minecraft:flat)");
                text_prop(ui, &mut dlg.props, "generator-settings", "Generator settings (JSON)");
            }
            bool_prop(ui, &mut dlg.props, "generate-structures", "Villages, temples, …");
            bool_prop(ui, &mut dlg.props, "allow-nether", "Nether");
            num_prop(ui, &mut dlg.props, "spawn-protection", "Spawn protection (blocks)", 0, 256);
            num_prop(ui, &mut dlg.props, "max-world-size", "World border radius", 1, 29_999_984);
        });
        ui.add_space(6.0);
        widgets::section(ui, &pal, "Gameplay", "The game mode's own settings (OneBlock's world, Hardcore, …) are applied on top.");
        egui::Grid::new("adv_play").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            choice_prop(ui, &mut dlg.props, "gamemode", "Player game mode", &["survival", "creative", "adventure", "spectator"]);
            choice_prop(ui, &mut dlg.props, "difficulty", "Difficulty", &["peaceful", "easy", "normal", "hard"]);
            bool_prop(ui, &mut dlg.props, "hardcore", "Hardcore");
            bool_prop(ui, &mut dlg.props, "pvp", "PvP");
            bool_prop(ui, &mut dlg.props, "allow-flight", "Allow flight");
            bool_prop(ui, &mut dlg.props, "enable-command-block", "Command blocks");
            bool_prop(ui, &mut dlg.props, "spawn-monsters", "Monsters");
            num_prop(ui, &mut dlg.props, "view-distance", "View distance", 3, 32);
            num_prop(ui, &mut dlg.props, "simulation-distance", "Simulation distance", 3, 32);
        });
        ui.add_space(6.0);
        widgets::section(ui, &pal, "Players and access", "");
        egui::Grid::new("adv_access").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            num_prop(ui, &mut dlg.props, "max-players", "Max players", 1, 1000);
            bool_prop(ui, &mut dlg.props, "white-list", "Whitelist");
            bool_prop(ui, &mut dlg.props, "enforce-whitelist", "Kick players not on it");
            bool_prop(ui, &mut dlg.props, "online-mode", "Online mode (Mojang accounts only)");
            text_prop(ui, &mut dlg.props, "motd", "MOTD");
            num_prop(ui, &mut dlg.props, "op-permission-level", "Operator level", 0, 4);
            num_prop(ui, &mut dlg.props, "player-idle-timeout", "Kick idle players after (min, 0 = never)", 0, 1440);
        });
        ui.add_space(6.0);
        setup::eula_box(ui, &pal, &mut dlg.eula, "Minecraft's server only runs once its EULA is accepted.");
        ui.checkbox(&mut dlg.start_after, "Start the server when it's installed");
    });
}

/// Save the new server, write its settings (and the game mode's data pack)
/// and install it.
fn create_server(
    app: &mut McApp,
    dlg: &NewServerDialog,
    release: &str,
    staged: Option<&community::Staged>,
) -> Result<(), String> {
    let cfg = ServerConfig {
        name: dlg.name.trim().to_string(),
        kind: dlg.kind,
        mc_version: dlg.mc.clone(),
        loader_version: dlg.loader_version.clone(),
        ram_mb: dlg.ram_mb,
        jvm_args: dlg.jvm_args.trim().to_string(),
        ..Default::default()
    };
    let svc = app.services().clone();
    cfg.save(&svc.paths, &svc.safe).map_err(|e| e.to_string())?;
    let dir = cfg.dir(&svc.paths);
    let props = dlg.final_props(release);
    mclaunch_server::write_properties(&svc.safe, &dir, &props).map_err(|e| e.to_string())?;
    let level = props.get("level-name").map(str::trim).filter(|l| !l.is_empty()).unwrap_or("world").to_string();
    if staged.is_none() {
        presets::write_datapack(&svc.safe, &dir.join(&level), dlg.mode, release).map_err(|e| e.to_string())?;
    }
    // the community mode's plugins, mods or data packs (data packs before
    // the world is first made)
    if let Some(st) = staged {
        let added = community::apply(&svc.safe, &dir, &level, st).map_err(|e| e.to_string())?;
        if !added.is_empty() {
            app.toast(crate::app::ToastKind::Success, format!("Installed {}", added.join(", ")));
        }
    }
    if dlg.eula {
        mclaunch_server::set_eula(&svc.safe, &dir, true).map_err(|e| e.to_string())?;
    }
    app.servers.push(cfg.clone());
    app.servers_ui.selected = Some(cfg.name.clone());
    if dlg.start_after {
        app.servers_ui.start_after_install.insert(cfg.name.clone());
    }
    app.install_server(cfg, true);
    Ok(())
}

/// A server with a community mode: download and check everything first
/// (nothing is created if that fails), then make the server.
fn create_community_server(app: &mut McApp, dlg: NewServerDialog, release: String) {
    let (Some(mode), Some(cand), Some(t)) = (dlg.community.special, dlg.community.candidate().cloned(), target(dlg.kind)) else {
        return;
    };
    let key = app.config.curseforge_key();
    let mc = dlg.mc.clone();
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let staging = app.services().paths.cache_dir().join("community-staging").join(format!("{:x}", nanos & 0xffff_ffff));
    let label = format!("Setting up {} with {}", mode.label(), cand.title);
    app.backend.job(label, move |j| async move {
        let l = Loaders::new(j.services.installer());
        let res = community::stage(&l, key.as_deref(), mode, &cand, &t, &mc, &staging, &j.progress).await;
        match res {
            Err(e) => {
                let _ = j.services.safe.remove_dir_all(&staging);
                let msg = format!("Nothing was set up: {e}");
                let back = msg.clone();
                j.backend.apply(move |app| {
                    let mut d = dlg;
                    d.error = Some(back);
                    app.servers_ui.new_dialog = Some(d);
                });
                anyhow::bail!("{msg}")
            }
            Ok(staged) => Ok(crate::backend::JobDone::quiet().then(move |app| {
                let res = create_server(app, &dlg, &release, Some(&staged));
                let _ = app.services().safe.remove_dir_all(&staging);
                match res {
                    Ok(()) => {
                        if dlg.community.client_instance && !staged.client_mods.is_empty() {
                            client_instance(app, &dlg, &staged);
                        }
                    }
                    Err(e) => {
                        let mut d = dlg;
                        d.error = Some(e);
                        app.servers_ui.new_dialog = Some(d);
                    }
                }
            })),
        }
    });
}

/// A new instance with the server's loader and the mods players need.
fn client_instance(app: &mut McApp, dlg: &NewServerDialog, staged: &community::Staged) {
    let software = match dlg.kind {
        ServerKind::Fabric => mclaunch_loaders::Software::Fabric,
        ServerKind::Forge => mclaunch_loaders::Software::Forge,
        ServerKind::NeoForge => mclaunch_loaders::Software::NeoForge,
        _ => return,
    };
    let name = mclaunch_core::instance::unique_name(&app.services().paths, &format!("{} (client)", dlg.name.trim()));
    let mut cfg = mclaunch_core::InstanceConfig::new(&name, &dlg.mc, app.config.default_ram_mb);
    cfg.icon = "🌍".into();
    let st = crate::views::instance_new::NewSetup {
        loader: Some(software),
        loader_version: dlg.loader_version.clone(),
        extra_mods: staged.client_mods.clone(),
        ..Default::default()
    };
    app.create_instance_with_setup(cfg, st);
}
