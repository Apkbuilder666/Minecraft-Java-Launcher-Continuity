//! Browse → project details: description, gallery, changelog and
//! dependencies of a Modrinth / CurseForge project, with Install and
//! Versions… right there.

use std::collections::HashMap;

use eframe::egui::{self, text::LayoutJob, Align, Color32, FontId, Layout, RichText, Sense, TextFormat, Ui};
use mclaunch_loaders::content::ContentKind;
use mclaunch_loaders::details::{self, Details};
use mclaunch_loaders::mods::{ProjectRef, Source};
use mclaunch_loaders::Loaders;

use crate::app::{McApp, ToastKind};
use crate::theme::Palette;
use crate::widgets;

/// Which Browse tab opened the page (decides how Install works).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Mod,
    Content(ContentKind),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Description,
    Gallery,
    Changelog,
    Dependencies,
}

enum Img {
    Loading,
    Ready(egui::TextureHandle),
    Failed,
}

pub struct Page {
    pub project: ProjectRef,
    pub page: String,
    pub origin: Origin,
    data: Option<Result<Details, String>>,
    tab: Tab,
    /// Projects opened from the dependencies list (Back returns to them).
    history: Vec<(ProjectRef, String)>,
    images: HashMap<String, Img>,
    /// Gallery image shown big.
    viewing: Option<usize>,
    open_release: Option<usize>,
}

#[derive(Default)]
pub struct DetailsUi {
    pub page: Option<Page>,
    dev_checked: bool,
}

fn project_page(p: &ProjectRef) -> String {
    match p.source {
        Source::Modrinth => format!("https://modrinth.com/project/{}", p.id),
        Source::CurseForge => format!("https://www.curseforge.com/projects/{}", p.id),
        Source::Local => String::new(),
    }
}

impl McApp {
    /// Developer aid (screenshots): `MCLAUNCH_DETAILS=<modrinth id>[:tab]`
    /// opens that project's page once.
    pub fn details_dev_aid(&mut self) {
        if std::mem::replace(&mut self.details_ui.dev_checked, true) {
            return;
        }
        let Ok(v) = std::env::var("MCLAUNCH_DETAILS") else { return };
        let (id, tab) = v.split_once(':').unwrap_or((&v, ""));
        let p = ProjectRef { source: Source::Modrinth, id: id.to_string(), title: id.to_string() };
        let page = project_page(&p);
        self.open_details(p, page, Origin::Mod);
        if let Some(pg) = &mut self.details_ui.page {
            pg.tab = match tab {
                "gallery" => Tab::Gallery,
                "changelog" => Tab::Changelog,
                "deps" => Tab::Dependencies,
                _ => Tab::Description,
            };
        }
    }

    /// Open the details page for a search result.
    pub fn open_details(&mut self, project: ProjectRef, page: String, origin: Origin) {
        self.details_ui.page = Some(Page {
            project,
            page,
            origin,
            data: None,
            tab: Tab::Description,
            history: Vec::new(),
            images: HashMap::new(),
            viewing: None,
            open_release: None,
        });
        self.load_details();
    }

    fn load_details(&mut self) {
        let Some(p) = &self.details_ui.page else { return };
        let project = p.project.clone();
        let key = self.config.curseforge_key();
        let installer = self.services().installer();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let l = Loaders::new(installer);
            let res = details::fetch(&l, key.as_deref(), &project).await.map_err(|e| e.to_string());
            b.apply(move |app| {
                if let Some(p) = &mut app.details_ui.page {
                    if p.project == project {
                        p.data = Some(res);
                    }
                }
            });
        });
    }

    /// Start loading an image (once).
    fn want_image(&mut self, url: &str, max: u32) {
        let Some(p) = &mut self.details_ui.page else { return };
        if url.is_empty() || p.images.contains_key(url) {
            return;
        }
        p.images.insert(url.to_string(), Img::Loading);
        let http = self.services().http.clone();
        let b = self.backend.clone();
        let url = url.to_string();
        self.backend.spawn(async move {
            let bytes = http.get_bytes(&url).await.ok();
            let u2 = url.clone();
            let tex = tokio::task::spawn_blocking(move || {
                let ctx = b.ctx();
                let t = bytes.and_then(|b| widgets::texture_from_bytes(&ctx, &u2, &b, max));
                (b, t)
            })
            .await;
            if let Ok((b, tex)) = tex {
                b.apply(move |app| {
                    if let Some(p) = &mut app.details_ui.page {
                        p.images.insert(url, tex.map(Img::Ready).unwrap_or(Img::Failed));
                    }
                });
            }
        });
    }
}

fn texture<'a>(p: &'a Page, url: &str) -> Option<&'a egui::TextureHandle> {
    match p.images.get(url) {
        Some(Img::Ready(t)) => Some(t),
        _ => None,
    }
}

fn compact(n: u64) -> String {
    match n {
        n if n >= 1_000_000 => format!("{:.1}M", n as f64 / 1e6),
        n if n >= 1_000 => format!("{:.1}k", n as f64 / 1e3),
        n => n.to_string(),
    }
}

enum Act {
    Back,
    Install,
    Versions,
    Url(String),
    Tab(Tab),
    Open(ProjectRef),
    View(Option<usize>),
    Release(Option<usize>),
}

pub fn show(app: &mut McApp, ui: &mut Ui) {
    let pal = app.pal;
    let Some(page) = &app.details_ui.page else { return };
    let mut acts = Vec::new();

    // Ask for the images this view needs.
    let mut want: Vec<(String, u32)> = Vec::new();
    if let Some(Ok(d)) = &page.data {
        if let Some(u) = &d.icon_url {
            want.push((u.clone(), 128));
        }
        match page.tab {
            Tab::Gallery => want.extend(d.gallery.iter().map(|g| (g.url.clone(), 900))),
            Tab::Dependencies => want.extend(d.dependencies.iter().filter_map(|x| x.icon_url.clone()).map(|u| (u, 96))),
            _ => {}
        }
    }
    for (u, max) in want {
        app.want_image(&u, max);
    }
    let Some(page) = &app.details_ui.page else { return };

    ui.horizontal(|ui| {
        let back = if page.history.is_empty() { "⬅ Back to results".to_string() } else { format!("⬅ Back to {}", page.history.last().map(|h| h.0.title.clone()).unwrap_or_default()) };
        if ui.button(back).clicked() {
            acts.push(Act::Back);
        }
        ui.label(widgets::dim(page.project.source.label(), &pal));
    });
    ui.add_space(8.0);

    // Install state for the button.
    let job = match page.origin {
        Origin::Mod => app.mods_ui.installing.get(&page.project.id).copied(),
        Origin::Content(_) => app.content_ui.installing.get(&format!("{:?}:{}", page.project.source, page.project.id)).copied(),
    };
    let installed_mod = page.origin == Origin::Mod
        && app.mods_ui.installed.iter().any(|m| m.record.as_ref().is_some_and(|r| r.source == page.project.source && r.project_id == page.project.id));

    let data = match &page.data {
        None => {
            widgets::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Loading {}…", page.project.title));
                });
            });
            finish(app, acts);
            return;
        }
        Some(Err(e)) => {
            widgets::card(ui, &pal, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(format!("Could not load the project: {e}")).color(pal.danger));
            });
            finish(app, acts);
            return;
        }
        Some(Ok(d)) => d,
    };

    // Header.
    widgets::card(ui, &pal, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(80.0, 80.0), Sense::hover());
            match data.icon_url.as_deref().and_then(|u| texture(page, u)) {
                Some(t) => {
                    ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().rect_filled(rect, 10.0, pal.panel_hi);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "📦", FontId::proportional(32.0), pal.dim);
                }
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 250.0);
                ui.horizontal(|ui| {
                    let title = if data.title.is_empty() { &page.project.title } else { &data.title };
                    ui.label(RichText::new(title).size(21.0).strong());
                    if !data.author.is_empty() {
                        ui.label(widgets::dim(format!("by {}", data.author), &pal));
                    }
                });
                if !data.summary.is_empty() {
                    ui.label(widgets::dim(&data.summary, &pal));
                }
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let mut facts = Vec::new();
                    if data.downloads > 0 {
                        facts.push(format!("⬇ {}", compact(data.downloads)));
                    }
                    if data.followers > 0 {
                        facts.push(format!("♥ {}", compact(data.followers)));
                    }
                    if !data.license.is_empty() {
                        facts.push(format!("⚖ {}", data.license));
                    }
                    if !data.updated.is_empty() {
                        facts.push(format!("📅 Updated {}", data.updated));
                    }
                    ui.label(widgets::dim(facts.join("   "), &pal));
                });
                ui.horizontal_wrapped(|ui| {
                    for c in data.categories.iter().take(8) {
                        widgets::badge(ui, c, pal.info);
                    }
                });
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                ui.vertical(|ui| {
                    if let Some(job) = job {
                        app.job_bar(ui, job, 220.0);
                    } else if installed_mod {
                        ui.label(RichText::new("✔ Installed").color(pal.accent).size(15.0));
                    } else {
                        let label = if page.origin == Origin::Content(ContentKind::Modpack) { "⬇ Install pack" } else { "⬇ Install" };
                        if ui.add_sized([220.0, 34.0], widgets::accent_button_widget(&pal, label)).clicked() {
                            acts.push(Act::Install);
                        }
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Versions…").clicked() {
                            acts.push(Act::Versions);
                        }
                        if ui.button("🌐 Website").clicked() {
                            acts.push(Act::Url(page.page.clone()));
                        }
                    });
                    for (label, url) in &data.links {
                        if ui.link(format!("🔗 {label}")).on_hover_text(url).clicked() {
                            acts.push(Act::Url(url.clone()));
                        }
                    }
                });
            });
        });
    });
    ui.add_space(8.0);

    if data.limited {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            ui.label("CurseForge only shares project details with an API key (Settings › Network). You can still install it, or open its page.");
        });
        finish(app, acts);
        return;
    }

    // Tabs.
    ui.horizontal(|ui| {
        let tabs = [
            (Tab::Description, "📖 Description".to_string()),
            (Tab::Gallery, format!("🖼 Gallery ({})", data.gallery.len())),
            (Tab::Changelog, format!("📜 Changelog ({})", data.releases.len())),
            (Tab::Dependencies, format!("🔗 Dependencies ({})", data.dependencies.len())),
        ];
        for (t, label) in tabs {
            if ui.selectable_label(page.tab == t, label).clicked() {
                acts.push(Act::Tab(t));
            }
        }
    });
    ui.add_space(6.0);

    egui::ScrollArea::vertical().id_salt(("details_scroll", page.tab as u8)).auto_shrink([false, false]).show(ui, |ui| {
        widgets::card(ui, &pal, |ui| {
            ui.set_width(ui.available_width());
            match page.tab {
                Tab::Description => {
                    let body = details::html_to_text(&data.body);
                    if body.trim().is_empty() {
                        ui.label(widgets::dim("No description.", &pal));
                    } else {
                        markdown(ui, &pal, &body);
                    }
                }
                Tab::Gallery => gallery(ui, &pal, page, data, &mut acts),
                Tab::Changelog => changelog(ui, &pal, page, data, &mut acts),
                Tab::Dependencies => dependencies(ui, &pal, page, data, &mut acts),
            }
        });
    });

    // Big image viewer.
    if let Some(i) = page.viewing {
        if let Some(g) = data.gallery.get(i) {
            let mut open = true;
            egui::Window::new(if g.title.is_empty() { "Gallery".to_string() } else { g.title.clone() })
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    let avail = ui.ctx().screen_rect().size() * 0.8;
                    if let Some(t) = texture(page, &g.url) {
                        let s = t.size_vec2();
                        let scale = (avail.x / s.x).min(avail.y / s.y).min(1.5);
                        ui.image((t.id(), s * scale));
                    } else {
                        ui.spinner();
                    }
                    if !g.description.is_empty() {
                        ui.label(widgets::dim(&g.description, &pal));
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(i > 0, egui::Button::new("◀ Previous")).clicked() {
                            acts.push(Act::View(Some(i - 1)));
                        }
                        ui.label(format!("{} / {}", i + 1, data.gallery.len()));
                        if ui.add_enabled(i + 1 < data.gallery.len(), egui::Button::new("Next ▶")).clicked() {
                            acts.push(Act::View(Some(i + 1)));
                        }
                    });
                });
            if !open {
                acts.push(Act::View(None));
            }
        }
    }
    finish(app, acts);
}

fn gallery(ui: &mut Ui, pal: &Palette, page: &Page, d: &Details, acts: &mut Vec<Act>) {
    if d.gallery.is_empty() {
        ui.label(widgets::dim("No pictures.", pal));
        return;
    }
    let cols = if ui.available_width() > 640.0 { 3 } else { 2 };
    let w = (ui.available_width() - 12.0 * (cols as f32 - 1.0)) / cols as f32 - 2.0;
    egui::Grid::new("details_gallery").num_columns(cols).spacing([12.0, 12.0]).show(ui, |ui| {
        for (i, g) in d.gallery.iter().enumerate() {
            let h = w * 9.0 / 16.0;
            ui.vertical(|ui| {
                ui.set_width(w);
                let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
                ui.painter().rect_filled(rect, 8.0, pal.panel_hi);
                match texture(page, &g.url) {
                    Some(t) => {
                        // cover-fit the picture into the tile
                        let s = t.size_vec2();
                        let (ta, ra) = (s.x / s.y, rect.width() / rect.height());
                        let uv = if ta > ra {
                            let f = ra / ta;
                            egui::Rect::from_min_max(egui::pos2((1.0 - f) / 2.0, 0.0), egui::pos2((1.0 + f) / 2.0, 1.0))
                        } else {
                            let f = ta / ra;
                            egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - f) / 2.0), egui::pos2(1.0, (1.0 + f) / 2.0))
                        };
                        ui.painter().image(t.id(), rect, uv, Color32::WHITE);
                    }
                    None => {
                        let failed = matches!(page.images.get(&g.url), Some(Img::Failed));
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, if failed { "✖" } else { "…" }, FontId::proportional(20.0), pal.dim);
                    }
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    acts.push(Act::View(Some(i)));
                }
                if !g.title.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&g.title).strong()).truncate());
                }
            });
            if i % cols == cols - 1 {
                ui.end_row();
            }
        }
    });
}

fn changelog(ui: &mut Ui, pal: &Palette, page: &Page, d: &Details, acts: &mut Vec<Act>) {
    if d.releases.is_empty() {
        ui.label(widgets::dim("No releases.", pal));
        return;
    }
    for (i, r) in d.releases.iter().enumerate() {
        let open = page.open_release == Some(i) || (page.open_release.is_none() && i == 0);
        let resp = ui
            .horizontal(|ui| {
                ui.label(if open { "⏷" } else { "⏵" });
                ui.label(RichText::new(if r.name.is_empty() { &r.version } else { &r.name }).strong());
                let color = match r.channel.as_str() {
                    "beta" => pal.warn,
                    "alpha" => pal.danger,
                    _ => pal.accent,
                };
                widgets::badge(ui, &r.channel, color);
                ui.label(widgets::dim(&r.date, pal));
                let mut gv = r.game_versions.clone();
                if gv.len() > 4 {
                    let n = gv.len();
                    gv.truncate(3);
                    gv.push(format!("+{}", n - 3));
                }
                let mut tags = r.loaders.clone();
                tags.extend(gv);
                ui.label(widgets::dim(tags.join(" · "), pal));
            })
            .response
            .interact(Sense::click());
        if resp.clicked() {
            acts.push(Act::Release(if open { Some(usize::MAX) } else { Some(i) }));
        }
        if open {
            ui.indent(("release", i), |ui| {
                if r.changelog.trim().is_empty() {
                    ui.label(widgets::dim("No changelog for this release.", pal));
                } else {
                    markdown(ui, pal, &details::html_to_text(&r.changelog));
                }
            });
        }
        ui.separator();
    }
}

fn dependencies(ui: &mut Ui, pal: &Palette, page: &Page, d: &Details, acts: &mut Vec<Act>) {
    if d.dependencies.is_empty() {
        ui.label(widgets::dim("This project needs nothing else.", pal));
        return;
    }
    ui.label(widgets::dim("Required ones are installed with it automatically.", pal));
    ui.add_space(6.0);
    for dep in &d.dependencies {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(36.0, 36.0), Sense::hover());
            match dep.icon_url.as_deref().and_then(|u| texture(page, u)) {
                Some(t) => {
                    ui.painter().image(t.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    ui.painter().rect_filled(rect, 6.0, pal.panel_hi);
                }
            }
            ui.label(RichText::new(&dep.project.title).strong());
            if dep.required {
                widgets::badge(ui, "required", pal.accent);
            } else {
                widgets::badge(ui, "optional", pal.dim);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Details ➡").clicked() {
                    acts.push(Act::Open(dep.project.clone()));
                }
            });
        });
        ui.add_space(4.0);
    }
}

fn finish(app: &mut McApp, acts: Vec<Act>) {
    for a in acts {
        let Some(p) = app.details_ui.page.as_mut() else { return };
        match a {
            Act::Back => match p.history.pop() {
                Some((proj, page)) => {
                    p.project = proj;
                    p.page = page;
                    p.data = None;
                    p.tab = Tab::Dependencies;
                    p.open_release = None;
                    app.load_details();
                }
                None => app.details_ui.page = None,
            },
            Act::Install => {
                let (proj, origin) = (p.project.clone(), p.origin);
                match origin {
                    Origin::Mod => app.install_mod(proj),
                    Origin::Content(_) => app.content_install(proj, None),
                }
            }
            Act::Versions => {
                let (proj, page, origin) = (p.project.clone(), p.page.clone(), p.origin);
                match origin {
                    Origin::Mod => app.open_picker(proj, page),
                    Origin::Content(_) => app.content_open_versions(proj),
                }
            }
            Act::Url(u) => {
                if let Err(e) = open::that_detached(&u) {
                    app.toast(ToastKind::Error, format!("Cannot open {u}: {e}"));
                }
            }
            Act::Tab(t) => p.tab = t,
            Act::Open(proj) => {
                let page = project_page(&proj);
                p.history.push((std::mem::replace(&mut p.project, proj), std::mem::replace(&mut p.page, page)));
                p.data = None;
                p.tab = Tab::Description;
                p.open_release = None;
                app.load_details();
            }
            Act::View(v) => p.viewing = v,
            Act::Release(r) => p.open_release = r,
        }
    }
}

// --------------------------------------------------------------- markdown

/// `**bold**`, `` `code` ``, `[text](url)` → styled text (links show their text).
fn inline(text: &str, pal: &Palette, size: f32, base: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal = TextFormat { font_id: FontId::proportional(size), color: base, ..Default::default() };
    let bold = TextFormat { font_id: FontId::proportional(size + 0.5), color: pal.text, ..Default::default() };
    let code = TextFormat { font_id: FontId::monospace(size - 1.0), color: pal.text, background: pal.panel_hi, ..Default::default() };
    // images go (the Gallery tab has them), then links keep their text
    let text = strip_images(text);
    let mut t = String::new();
    let mut rest = text.as_str();
    while let Some(i) = rest.find('[') {
        let is_img = i > 0 && rest[..i].ends_with('!');
        let Some(close) = rest[i..].find("](") else { break };
        let Some(end) = rest[i + close..].find(')') else { break };
        let label = &rest[i + 1..i + close];
        t.push_str(&rest[..if is_img { i - 1 } else { i }]);
        if !is_img {
            t.push_str(label);
        }
        rest = &rest[i + close + end + 1..];
    }
    t.push_str(rest);
    let mut is_bold = false;
    let mut is_code = false;
    let mut buf = String::new();
    let flush = |job: &mut LayoutJob, buf: &mut String, b: bool, c: bool| {
        if !buf.is_empty() {
            job.append(buf, 0.0, if c { code.clone() } else if b { bold.clone() } else { normal.clone() });
            buf.clear();
        }
    };
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            flush(&mut job, &mut buf, is_bold, is_code);
            is_code = !is_code;
        } else if !is_code && matches!(chars[i], '*' | '_') && chars.get(i + 1) == Some(&chars[i]) {
            flush(&mut job, &mut buf, is_bold, is_code);
            is_bold = !is_bold;
            i += 1;
        } else {
            buf.push(chars[i]);
        }
        i += 1;
    }
    flush(&mut job, &mut buf, is_bold, is_code);
    job.wrap.max_width = f32::INFINITY;
    job
}

/// Remove `![alt](url)` and links whose text was only an image
/// (`[![badge](img)](url)`).
fn strip_images(text: &str) -> String {
    let mut s = text.to_string();
    while let Some(i) = s.find("![") {
        let Some(close) = s[i..].find("](") else { break };
        let Some(end) = s[i + close..].find(')') else { break };
        s.replace_range(i..i + close + end + 1, "");
    }
    while let Some(i) = s.find("[](") {
        let Some(end) = s[i..].find(')') else { break };
        s.replace_range(i..i + end + 1, "");
    }
    s
}

/// A small markdown renderer: headings, lists, quotes, rules, code blocks.
pub fn markdown(ui: &mut Ui, pal: &Palette, text: &str) {
    let width = ui.available_width();
    let mut in_code = false;
    let mut code = String::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            if in_code {
                egui::Frame::new().fill(pal.panel_hi).corner_radius(egui::CornerRadius::same(6)).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                    ui.set_width(width - 20.0);
                    ui.label(RichText::new(code.trim_end()).monospace());
                });
                code.clear();
            }
            in_code = !in_code;
            continue;
        }
        if in_code {
            code.push_str(line);
            code.push('\n');
            continue;
        }
        let t = line.trim_start();
        if t.is_empty() {
            ui.add_space(6.0);
            continue;
        }
        if strip_images(t).trim().is_empty() {
            continue;
        }
        let wrap = |mut job: LayoutJob| {
            job.wrap.max_width = width - 30.0;
            job
        };
        if let Some(h) = t.strip_prefix("# ") {
            ui.add_space(6.0);
            ui.label(wrap(inline(h, pal, 20.0, pal.text)));
        } else if let Some(h) = t.strip_prefix("## ") {
            ui.add_space(4.0);
            ui.label(wrap(inline(h, pal, 17.0, pal.text)));
        } else if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("#### ")) {
            ui.label(wrap(inline(h, pal, 15.0, pal.text)));
        } else if t == "---" || t == "***" || t == "___" {
            ui.separator();
        } else if let Some(q) = t.strip_prefix("> ").or_else(|| t.strip_prefix('>')) {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 18.0), Sense::hover());
                ui.painter().rect_filled(r, 1.0, pal.accent);
                ui.label(wrap(inline(q, pal, 14.0, pal.dim)));
            });
        } else if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) {
            let indent = (line.len() - t.len()) as f32 * 4.0;
            ui.horizontal_top(|ui| {
                ui.add_space(8.0 + indent);
                ui.label(RichText::new("•").color(pal.accent));
                ui.label(wrap(inline(item, pal, 14.0, pal.text)));
            });
        } else if let Some((n, item)) = t.split_once(". ").filter(|(n, _)| !n.is_empty() && n.len() <= 3 && n.chars().all(|c| c.is_ascii_digit())) {
            ui.horizontal_top(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(format!("{n}.")).color(pal.accent));
                ui.label(wrap(inline(item, pal, 14.0, pal.text)));
            });
        } else {
            ui.label(wrap(inline(t, pal, 14.0, pal.text)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_markdown() {
        let pal = Palette::new(mclaunch_core::config::Theme::Dark, "#5DBB63");
        let job = inline("Get **Sodium** from [Modrinth](https://x) ![img](y.png) `code`", &pal, 14.0, pal.text);
        assert_eq!(job.text, "Get Sodium from Modrinth  code");
        assert_eq!(job.sections.len(), 4);
        assert_eq!(strip_images("[![Buy me a coffee](https://a/b.png)](https://c) after"), " after");
    }
}
