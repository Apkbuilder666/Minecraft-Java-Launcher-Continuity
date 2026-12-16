//! Server screen tabs: Players (who is online, op / kick / ban, whitelist)
//! and Appearance (server icon and MOTD with a live preview of the
//! multiplayer list entry).

use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Ui};
use mclaunch_server::ServerConfig;

use crate::app::{McApp, ToastKind};
use crate::motd;
use crate::servers::{read_name_list, valid_player};
use crate::widgets;

/// Player lists read from the server folder.
#[derive(Default)]
pub struct PlayerLists {
    pub server: String,
    pub ops: Vec<String>,
    pub whitelist: Vec<String>,
    pub banned: Vec<String>,
    read_at: Option<Instant>,
}

/// The Appearance tab's unsaved edits.
pub struct Appearance {
    pub server: String,
    pub motd: String,
    /// 64×64 PNG, or `None` for no icon.
    pub icon: Option<Vec<u8>>,
    pub icon_tex: Option<egui::TextureHandle>,
    pub dirty: bool,
    /// Character index of the text cursor (where codes are inserted).
    pub cursor: usize,
}

#[derive(Default)]
pub struct ServerTabsUi {
    pub lists: PlayerLists,
    pub add_name: String,
    pub appearance: Option<Appearance>,
}

/// A quick command button row for the console.
pub fn quick_commands(app: &mut McApp, ui: &mut Ui, cfg: &ServerConfig, running: bool) {
    ui.horizontal(|ui| {
        ui.label(widgets::dim("Quick:", &app.pal));
        for (label, cmd, hint) in [
            ("👥 Who's on", "list", "List the players online"),
            ("☀ Day", "time set day", "Set the time to morning"),
            ("☁ Clear weather", "weather clear", "Stop rain and storms"),
            ("💾 Save world", "save-all", "Write the world to disk now"),
        ] {
            if ui.add_enabled(running, egui::Button::new(label).small()).on_hover_text(hint).clicked() {
                app.send_server_command(&cfg.name, cmd.to_string());
            }
        }
    });
}

// ------------------------------------------------------------- players

pub fn players_tab(app: &mut McApp, ui: &mut Ui, cfg: &ServerConfig, running: bool) {
    let pal = app.pal;
    let dir = app.services().paths.server_dir(&cfg.name);
    let st = &mut app.server_tabs.lists;
    if st.server != cfg.name || st.read_at.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
        st.server = cfg.name.clone();
        st.ops = read_name_list(&dir, "ops.json");
        st.whitelist = read_name_list(&dir, "whitelist.json");
        st.banned = read_name_list(&dir, "banned-players.json");
        st.read_at = Some(Instant::now());
        ui.ctx().request_repaint_after(Duration::from_secs(2));
    }
    let online: Vec<String> = app
        .running_servers
        .get(&cfg.name)
        .map(|s| s.players.iter().cloned().collect())
        .unwrap_or_default();
    let max = app
        .servers_ui
        .props
        .as_ref()
        .filter(|(n, _)| n == &cfg.name)
        .and_then(|(_, p)| p.get("max-players").and_then(|v| v.trim().parse::<u32>().ok()));
    let whitelist_on = app
        .servers_ui
        .props
        .as_ref()
        .filter(|(n, _)| n == &cfg.name)
        .is_some_and(|(_, p)| p.get("white-list").map(str::trim) == Some("true"));
    let (ops, whitelist, banned) = (st.ops.clone(), st.whitelist.clone(), st.banned.clone());
    let mut cmds: Vec<String> = Vec::new();

    if !running {
        egui::Frame::new()
            .fill(pal.info.gamma_multiply(0.12))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("ℹ Start the server to see who is online and to change these lists.").color(pal.info));
            });
        ui.add_space(8.0);
    }

    egui::ScrollArea::vertical().id_salt("server_players").auto_shrink([false, false]).show(ui, |ui| {
        let col_w = ((ui.available_width() - 30.0) / 2.0).max(240.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(col_w);
                widgets::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let count = match max {
                            Some(m) => format!("Online · {}/{m}", online.len()),
                            None => format!("Online · {}", online.len()),
                        };
                        widgets::section(ui, &pal, &count, "");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.add_enabled(running, egui::Button::new("⟳").small()).on_hover_text("Ask the server (list)").clicked() {
                                cmds.push("list".into());
                            }
                        });
                    });
                    if online.is_empty() {
                        ui.label(widgets::dim(if running { "Nobody is online." } else { "The server is stopped." }, &pal));
                    }
                    for p in &online {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("• {p}")).color(pal.accent));
                            if ops.contains(p) {
                                widgets::badge(ui, "op", pal.warn);
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.menu_button("☰", |ui| {
                                    if ui.button("🔨 Ban").clicked() {
                                        cmds.push(format!("ban {p}"));
                                        ui.close_menu();
                                    }
                                    if ui.button("📍 Teleport to spawn").clicked() {
                                        cmds.push(format!("tp {p} 0 ~ 0"));
                                        ui.close_menu();
                                    }
                                    for (mode, label) in [("survival", "Survival"), ("creative", "Creative"), ("spectator", "Spectator")] {
                                        if ui.button(format!("Game mode: {label}")).clicked() {
                                            cmds.push(format!("gamemode {mode} {p}"));
                                            ui.close_menu();
                                        }
                                    }
                                });
                                if ui.small_button("Kick").clicked() {
                                    cmds.push(format!("kick {p}"));
                                }
                                if ops.contains(p) {
                                    if ui.small_button("Deop").clicked() {
                                        cmds.push(format!("deop {p}"));
                                    }
                                } else if ui.small_button("Op").on_hover_text("Give operator (admin) rights").clicked() {
                                    cmds.push(format!("op {p}"));
                                }
                            });
                        });
                    }
                });
                ui.add_space(10.0);
                name_list_card(ui, &pal, "Operators", "Players with admin rights (ops.json).", &ops, running, "deop", &mut cmds);
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(col_w);
                widgets::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        widgets::section(ui, &pal, "Whitelist", "");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (label, cmd) = if whitelist_on { ("Turn off", "whitelist off") } else { ("Turn on", "whitelist on") };
                            if ui.add_enabled(running, egui::Button::new(label).small()).clicked() {
                                cmds.push(cmd.into());
                            }
                            widgets::badge(ui, if whitelist_on { "on" } else { "off" }, if whitelist_on { pal.accent } else { pal.dim });
                        });
                    });
                    ui.label(widgets::dim("When on, only these players can join. Recommended if friends join over the internet.", &pal));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let name = &mut app.server_tabs.add_name;
                        let resp = ui.add_enabled(running, egui::TextEdit::singleline(name).hint_text("player name").desired_width(160.0));
                        let ok = valid_player(name.trim());
                        let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (ui.add_enabled(running && ok, egui::Button::new("+ Add")).clicked() || (enter && ok)) && running {
                            cmds.push(format!("whitelist add {}", name.trim()));
                            name.clear();
                        }
                    });
                    ui.add_space(4.0);
                    list_rows(ui, &pal, &whitelist, running, "whitelist remove", "Remove", &mut cmds);
                });
                ui.add_space(10.0);
                name_list_card(ui, &pal, "Banned", "Players who cannot join (banned-players.json).", &banned, running, "pardon", &mut cmds);
            });
        });
    });

    for c in cmds {
        app.send_server_command(&cfg.name, c);
    }
}

fn list_rows(ui: &mut Ui, pal: &crate::theme::Palette, names: &[String], running: bool, cmd: &str, label: &str, cmds: &mut Vec<String>) {
    if names.is_empty() {
        ui.label(widgets::dim("Empty.", pal));
    }
    for n in names {
        ui.horizontal(|ui| {
            ui.label(n);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(running, egui::Button::new(label).small()).clicked() {
                    cmds.push(format!("{cmd} {n}"));
                }
            });
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn name_list_card(ui: &mut Ui, pal: &crate::theme::Palette, title: &str, text: &str, names: &[String], running: bool, cmd: &str, cmds: &mut Vec<String>) {
    widgets::card(ui, pal, |ui| {
        ui.set_width(ui.available_width());
        widgets::section(ui, pal, &format!("{title} · {}", names.len()), text);
        let label = if cmd == "deop" { "Deop" } else { "Unban" };
        list_rows(ui, pal, names, running, cmd, label, cmds);
    });
}

// ---------------------------------------------------------- performance

pub fn performance_tab(app: &mut McApp, ui: &mut Ui, cfg: &ServerConfig) {
    use crate::serverstats::{Series, KEEP};
    let pal = app.pal;
    let Some(s) = app.running_servers.get(&cfg.name) else {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("The server is stopped").strong());
            ui.label(widgets::dim("Start it to see its TPS, memory and players over the last 30 minutes.", &pal));
        });
        return;
    };
    ui.ctx().request_repaint_after(Duration::from_secs(1));
    let now = Instant::now();
    let pts = |series: &Series| -> Vec<(f32, f64)> {
        series.points.iter().map(|p| (now.duration_since(p.at).as_secs_f32(), p.value)).collect()
    };
    let span = KEEP.as_secs_f32().min(s.started.elapsed().as_secs_f32().max(60.0));
    let max_players = app
        .servers_ui
        .props
        .as_ref()
        .filter(|(n, _)| n == &cfg.name)
        .and_then(|(_, p)| p.get("max-players").and_then(|v| v.trim().parse::<f64>().ok()));

    // Current values.
    let w = ((ui.available_width() - 2.0 * 10.0) / 3.0).max(150.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let tps = match (s.stats.tps_command, s.stats.tps.last()) {
            (None, _) => "n/a".to_string(),
            (_, Some(t)) => format!("{t:.1}"),
            (_, None) if !s.ready => "starting…".into(),
            (_, None) => "…".into(),
        };
        widgets::stat_tile(ui, &pal, "TPS (20 = full speed)", tps, w);
        let mem = s.stats.memory_mb.last().map(|m| format!("{:.0} / {} MB", m, cfg.ram_mb)).unwrap_or_else(|| "…".into());
        widgets::stat_tile(ui, &pal, "Memory", mem, w);
        let players = match max_players {
            Some(m) => format!("{} / {m:.0}", s.players.len()),
            None => s.players.len().to_string(),
        };
        widgets::stat_tile(ui, &pal, "Players online", players, w);
    });
    ui.add_space(10.0);
    let span_label = if span >= 120.0 { format!("last {:.0} minutes", span / 60.0) } else { "last minute".into() };
    egui::ScrollArea::vertical().id_salt("server_perf").auto_shrink([false, false]).show(ui, |ui| {
        let chart = |ui: &mut Ui, title: &str, note: &str, data: Vec<(f32, f64)>, top: Option<f64>, limit: Option<f64>, color: egui::Color32, unit: &str| {
            widgets::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).strong());
                    ui.label(widgets::dim(note, &pal));
                });
                widgets::line_chart(ui, &pal, &data, span, top, limit, color, 110.0, unit);
            });
            ui.add_space(8.0);
        };
        let tps_color = match s.stats.tps.last() {
            Some(t) if t < 15.0 => pal.danger,
            Some(t) if t < 19.0 => pal.warn,
            _ => pal.accent,
        };
        match s.stats.tps_command {
            Some(cmd) => chart(ui, "TPS", &format!("{span_label} · from \"{cmd}\" every 15 s"), pts(&s.stats.tps), Some(20.0), None, tps_color, ""),
            None => {
                widgets::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new("TPS").strong());
                    ui.label(widgets::dim("This server has no command that reports TPS (vanilla and Fabric before 1.20.3).", &pal));
                });
                ui.add_space(8.0);
            }
        }
        chart(ui, "Memory", &format!("{span_label} · dashed line: the RAM setting"), pts(&s.stats.memory_mb), None, Some(cfg.ram_mb as f64), pal.info, " MB");
        chart(ui, "Players", &span_label, pts(&s.stats.players), max_players.map(|m| m.max(1.0)), None, pal.accent, "");
    });
}

// ----------------------------------------------------------- appearance

fn load_appearance(app: &mut McApp, ctx: &egui::Context, name: &str) -> Appearance {
    let dir = app.services().paths.server_dir(name);
    let props = mclaunch_server::read_properties(&dir);
    let icon = std::fs::read(dir.join("server-icon.png")).ok();
    let icon_tex = icon.as_ref().and_then(|b| widgets::texture_from_bytes(ctx, &format!("server-icon-{name}"), b, 64));
    let motd = props.get_text("motd").unwrap_or_else(|| "A Minecraft Server".into());
    Appearance { server: name.to_string(), cursor: motd.chars().count(), motd, icon, icon_tex, dirty: false }
}

/// Square-crop and scale an image to the 64×64 PNG Minecraft wants.
pub fn make_icon(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("not an image: {e}"))?;
    let side = img.width().min(img.height());
    let x = (img.width() - side) / 2;
    let y = (img.height() - side) / 2;
    let sq = img.crop_imm(x, y, side, side);
    // Pixel art stays sharp; photos are smoothed.
    let filter = if side <= 64 || side % 64 == 0 && side <= 512 {
        image::imageops::FilterType::Nearest
    } else {
        image::imageops::FilterType::Lanczos3
    };
    let out = sq.resize_exact(64, 64, filter).to_rgba8();
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(out)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(png)
}

/// A server icon from a skin's face (with the hat layer), 8× bigger.
pub fn face_icon(skin: &crate::skin::SkinImage) -> Vec<u8> {
    let mut img = image::RgbaImage::new(64, 64);
    for y in 0..8 {
        for x in 0..8 {
            let base = skin.get(8 + x, 8 + y);
            let hat = skin.get(40 + x, 8 + y);
            let a = hat[3] as u32;
            let mix = |b: u8, h: u8| ((b as u32 * (255 - a) + h as u32 * a) / 255) as u8;
            let c = [mix(base[0], hat[0]), mix(base[1], hat[1]), mix(base[2], hat[2]), 255];
            for dy in 0..8 {
                for dx in 0..8 {
                    img.put_pixel((x * 8 + dx) as u32, (y * 8 + dy) as u32, image::Rgba(c));
                }
            }
        }
    }
    let mut png = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
    png
}

/// The entry as the multiplayer screen draws it.
fn preview(ui: &mut Ui, a: &Appearance, title: &str, players: (usize, u32)) {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x1b, 0x1b, 0x1b))
        .stroke(egui::Stroke::new(1.0_f32, Color32::from_gray(0x80)))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width().min(560.0));
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), Sense::hover());
                match &a.icon_tex {
                    Some(t) => {
                        ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    }
                    None => {
                        // The game's "unknown server" pack icon, roughly.
                        ui.painter().rect_filled(rect, 0.0, Color32::from_rgb(0x55, 0x55, 0x55));
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "?", egui::FontId::monospace(30.0), Color32::from_gray(0xCC));
                    }
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).monospace().size(14.0).color(Color32::WHITE));
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            // signal bars
                            let (r, _) = ui.allocate_exact_size(egui::vec2(12.0, 10.0), Sense::hover());
                            for i in 0..5 {
                                let h = 2.0 + i as f32 * 2.0;
                                let bar = egui::Rect::from_min_size(egui::pos2(r.left() + i as f32 * 2.4, r.bottom() - h), egui::vec2(1.6, h));
                                ui.painter().rect_filled(bar, 0.0, Color32::from_rgb(0x55, 0xFF, 0x55));
                            }
                            ui.label(RichText::new(format!("{}/{}", players.0, players.1)).monospace().size(13.0).color(Color32::from_gray(0xAA)));
                        });
                    });
                    motd::label(ui, &a.motd, 13.0);
                });
            });
        });
}

pub fn appearance_tab(app: &mut McApp, ui: &mut Ui, cfg: &ServerConfig) {
    let pal = app.pal;
    let ctx = ui.ctx().clone();
    if app.server_tabs.appearance.as_ref().is_none_or(|a| a.server != cfg.name) {
        let a = load_appearance(app, &ctx, &cfg.name);
        app.server_tabs.appearance = Some(a);
    }
    let max = app
        .servers_ui
        .props
        .as_ref()
        .filter(|(n, _)| n == &cfg.name)
        .and_then(|(_, p)| p.get("max-players").and_then(|v| v.trim().parse().ok()))
        .unwrap_or(20);
    let players = (app.running_servers.get(&cfg.name).map(|s| s.players.len()).unwrap_or(0), max);
    let skin_names = app.skin_names();

    let mut save = false;
    let mut revert = false;
    let mut pick_image = false;
    let mut face: Option<String> = None;
    let mut remove_icon = false;
    let Some(a) = app.server_tabs.appearance.as_mut() else { return };

    egui::ScrollArea::vertical().id_salt("server_appearance").auto_shrink([false, false]).show(ui, |ui| {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            widgets::section(ui, &pal, "Preview", "How the server looks in the game's Multiplayer list.");
            preview(ui, a, &cfg.name, players);
        });
        ui.add_space(10.0);
        ui.horizontal_top(|ui| {
            let w = ((ui.available_width() - 30.0) / 2.0).max(240.0);
            ui.vertical(|ui| {
                ui.set_width(w);
                widgets::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    widgets::section(ui, &pal, "Icon", "server-icon.png, 64×64. Any picture is cropped to a square and scaled.");
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("🖼 Choose picture…").clicked() {
                            pick_image = true;
                        }
                        ui.menu_button("👤 Use a skin's face", |ui| {
                            if skin_names.is_empty() {
                                ui.label("No skins yet (make one on the Skins screen)");
                            }
                            for n in &skin_names {
                                if ui.button(n).clicked() {
                                    face = Some(n.clone());
                                    ui.close_menu();
                                }
                            }
                        });
                        if ui.add_enabled(a.icon.is_some(), egui::Button::new("Remove")).clicked() {
                            remove_icon = true;
                        }
                    });
                });
            });
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(w);
                widgets::card(ui, &pal, |ui| {
                    ui.set_width(ui.available_width());
                    widgets::section(ui, &pal, "Message of the day", "Two lines. Click a colour or style to insert it at the cursor.");
                    let mut insert: Option<char> = None;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
                        for (code, name, color) in motd::COLORS {
                            let (r, resp) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), Sense::click());
                            ui.painter().rect_filled(r, 3.0, color);
                            ui.painter().rect_stroke(r, 3.0, egui::Stroke::new(1.0_f32, Color32::from_black_alpha(140)), egui::StrokeKind::Inside);
                            if resp.on_hover_text(format!("{name} (§{code})")).clicked() {
                                insert = Some(code);
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        for (code, label, tip) in motd::STYLES {
                            let text = match code {
                                'l' => RichText::new(label).strong(),
                                'o' => RichText::new(label).italics(),
                                'n' => RichText::new(label).underline(),
                                'm' => RichText::new(label).strikethrough(),
                                _ => RichText::new(label),
                            };
                            if ui.small_button(text).on_hover_text(format!("{tip} (§{code})")).clicked() {
                                insert = Some(code);
                            }
                        }
                    });
                    let out = egui::TextEdit::multiline(&mut a.motd)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .font(egui::TextStyle::Monospace)
                        .show(ui);
                    if out.response.changed() {
                        a.dirty = true;
                    }
                    if let Some(r) = out.cursor_range {
                        a.cursor = r.primary.ccursor.index;
                    }
                    if let Some(code) = insert {
                        let at = a.motd.char_indices().nth(a.cursor).map(|(i, _)| i).unwrap_or(a.motd.len());
                        a.motd.insert_str(at, &format!("§{code}"));
                        a.cursor += 2;
                        a.dirty = true;
                    }
                    // Keep it to two lines.
                    if a.motd.matches('\n').count() > 1 {
                        let mut it = a.motd.splitn(3, '\n');
                        a.motd = format!("{}\n{}", it.next().unwrap_or(""), it.next().unwrap_or(""));
                    }
                    for (i, line) in a.motd.split('\n').enumerate() {
                        let n = motd::plain(line).chars().count();
                        let txt = format!("Line {}: {n}/59 characters", i + 1);
                        ui.label(if n > 59 { RichText::new(txt + " (the end is cut off in game)").color(pal.warn) } else { widgets::dim(txt, &pal) });
                    }
                });
            });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(a.dirty, widgets::accent_button_widget(&pal, "💾 Save")).clicked() {
                save = true;
            }
            if ui.add_enabled(a.dirty, egui::Button::new("Revert")).clicked() {
                revert = true;
            }
            ui.label(widgets::dim("Restart the server for changes to show.", &pal));
        });
    });

    let mut new_icon: Option<Option<Vec<u8>>> = None;
    if remove_icon {
        new_icon = Some(None);
    }
    if let Some(n) = face {
        match crate::views::skins::load_skin(&app.services().paths, &n) {
            Ok((img, _)) => new_icon = Some(Some(face_icon(&img))),
            Err(e) => app.toast(ToastKind::Error, e),
        }
    }
    if let Some(icon) = new_icon {
        set_icon(app, &ctx, icon);
    }
    if pick_image {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Server icon")
            .add_filter("Pictures", &["png", "jpg", "jpeg", "gif", "webp"])
            .pick_file();
        let b = app.backend.clone();
        app.backend.spawn(async move {
            let Some(f) = dialog.await else { return };
            let res = tokio::fs::read(f.path()).await.map_err(|e| e.to_string()).and_then(|b| make_icon(&b));
            b.apply(move |app| match res {
                Ok(png) => {
                    let ctx = app.backend.ctx();
                    set_icon(app, &ctx, Some(png));
                }
                Err(e) => app.toast(ToastKind::Error, e),
            });
        });
    }
    if revert {
        app.server_tabs.appearance = None;
    }
    if save {
        save_appearance(app, &cfg.name);
    }
}

fn set_icon(app: &mut McApp, ctx: &egui::Context, icon: Option<Vec<u8>>) {
    if let Some(a) = app.server_tabs.appearance.as_mut() {
        a.icon_tex = icon.as_ref().and_then(|b| widgets::texture_from_bytes(ctx, &format!("server-icon-{}-{}", a.server, b.len()), b, 64));
        a.icon = icon;
        a.dirty = true;
    }
}

fn save_appearance(app: &mut McApp, name: &str) {
    let svc = app.services().clone();
    let Some(a) = app.server_tabs.appearance.as_mut() else { return };
    let dir = svc.paths.server_dir(name);
    let mut props = mclaunch_server::read_properties(&dir);
    props.set_text("motd", &a.motd);
    let res = mclaunch_server::write_properties(&svc.safe, &dir, &props).map_err(|e| e.to_string()).and_then(|_| {
        let icon = dir.join("server-icon.png");
        match &a.icon {
            Some(png) => svc.safe.write(&icon, png).map_err(|e| e.to_string()),
            None if icon.exists() => svc.safe.trash_file(&icon).map_err(|e| e.to_string()),
            None => Ok(()),
        }
    });
    match res {
        Ok(()) => {
            a.dirty = false;
            // Keep the server.properties tab in step.
            if app.servers_ui.props.as_ref().is_some_and(|(n, _)| n == name) {
                app.servers_ui.props = Some((name.to_string(), props));
            }
            app.toast(ToastKind::Success, "Saved the icon and message of the day");
        }
        Err(e) => app.toast(ToastKind::Error, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_64_px_pngs() {
        let mut big = image::RgbaImage::new(300, 200);
        big.put_pixel(150, 100, image::Rgba([255, 0, 0, 255]));
        let mut b = Vec::new();
        image::DynamicImage::ImageRgba8(big).write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png).unwrap();
        let icon = image::load_from_memory(&make_icon(&b).unwrap()).unwrap();
        assert_eq!((icon.width(), icon.height()), (64, 64));
        assert!(make_icon(b"nope").is_err());
        let face = image::load_from_memory(&face_icon(&crate::skin::starter(false, crate::skin::ArmModel::Classic))).unwrap();
        assert_eq!((face.width(), face.height()), (64, 64));
    }
}
