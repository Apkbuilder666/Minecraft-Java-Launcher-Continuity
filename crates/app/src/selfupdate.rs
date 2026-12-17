//! Launcher self-update from the project's GitHub releases.
//!
//! At startup (if allowed in Settings) the launcher asks GitHub for the
//! repository's **Latest release** (the one GitHub marks "Latest") and, when
//! that is not the version running, shows a window asking whether to update.
//! Tags are not compared to find the newest one: whichever release is marked
//! Latest on GitHub is the one offered. Nothing is
//! downloaded or replaced unless the user clicks **Update now**; then the
//! file for this platform is downloaded, checked (size and, when GitHub
//! gives one, SHA-256), and swapped in next to the old program, which is
//! kept as a backup until the next update. The new version starts when the
//! user clicks **Restart**.

use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};
use mclaunch_core::{Progress, ProgressFn, LAUNCHER_VERSION};
use mclaunch_download::Http;
use serde::Deserialize;
use sha2::Digest;

use crate::app::{McApp, ToastKind};
use crate::backend::{JobDone, JobId};
use crate::widgets;

/// GitHub repository the releases come from.
pub const REPO: &str = "Apkbuilder666/Minecraft-Java-Launcher-Continuity";

/// The releases API (`MCLAUNCH_UPDATE_URL` overrides it, for testing):
/// `<base>/latest` is the Latest release, `<base>?per_page=…` the list.
fn releases_api() -> String {
    std::env::var("MCLAUNCH_UPDATE_URL")
        .map(|u| u.trim_end_matches('/').to_string())
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases"))
}

pub fn releases_page() -> String {
    format!("https://github.com/{REPO}/releases")
}

// ------------------------------------------------------------ versions

/// `v1.2.3` / `1.2.3` → `(1, 2, 3, 0)`. A hotfix of a release
/// (`v1.2.0-hotfix`, `v1.2.0-hotfix2`) sorts just after it:
/// `(1, 2, 0, 1)`, `(1, 2, 0, 2)`. Other pre-release tags (`-beta`) are
/// not versions to update to.
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64, u64)> {
    let t = tag.trim();
    let t = t.strip_prefix(['v', 'V']).unwrap_or(t);
    let (core, suffix) = match t.split_once('-') {
        Some((c, s)) => (c, Some(s)),
        None => (t, None),
    };
    let hotfix = match suffix {
        None => 0,
        Some(s) => {
            let n = s.to_ascii_lowercase().strip_prefix("hotfix")?.to_string();
            if n.is_empty() {
                1
            } else {
                n.trim_start_matches(['-', '.']).parse().ok()?
            }
        }
    };
    let mut parts = core.split('.');
    let a = parts.next()?.parse().ok()?;
    let b = parts.next()?.parse().ok()?;
    let c = parts.next().map(|p| p.parse().ok()).unwrap_or(Some(0))?;
    if parts.next().is_some() {
        return None;
    }
    Some((a, b, c, hotfix))
}

/// Start of this build's release file name (as made by the release workflow).
pub fn platform_prefix() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("mclaunch-windows-x64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("mclaunch-linux-x64")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("mclaunch-macos-apple-silicon")
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some("mclaunch-macos-intel")
    } else {
        None
    }
}

/// `mclaunch-windows-x64-v1.1.8.zip`, `mclaunch-linux-x64-v1.1.8.tar.gz`.
fn asset_name(prefix: &str, version: &str) -> String {
    let ext = if prefix.contains("windows") { "zip" } else { "tar.gz" };
    format!("{prefix}-v{version}.{ext}")
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<GhAsset>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GhAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
    /// `sha256:<hex>` on newer GitHub releases.
    #[serde(default)]
    pub digest: Option<String>,
}

/// A newer release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// `1.1.8` (no `v`).
    pub version: String,
    pub title: String,
    pub notes: String,
    pub page: String,
    /// This platform's file, if the release has one.
    pub asset: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: Option<String>,
}

/// `v1.2.1` → `1.2.1`.
fn tag_version(tag: &str) -> String {
    let t = tag.trim();
    t.strip_prefix(['v', 'V']).unwrap_or(t).to_string()
}

/// The Latest release, if it is not the version running. A running version
/// that is newer than it (a build of your own) is not offered an older one.
pub fn offer(latest: &GhRelease, current: &str, prefix: Option<&str>) -> Option<Release> {
    if latest.draft || latest.prerelease {
        return None;
    }
    let version = tag_version(&latest.tag_name);
    if version.is_empty() || version.eq_ignore_ascii_case(tag_version(current).as_str()) {
        return None;
    }
    if let (Some(cur), Some(new)) = (parse_version(current), parse_version(&version)) {
        if cur >= new {
            return None;
        }
    }
    let asset = prefix.and_then(|p| {
        let want = asset_name(p, &version);
        // Exact name first, else any file for this platform.
        latest
            .assets
            .iter()
            .find(|a| a.name == want)
            .or_else(|| latest.assets.iter().find(|a| a.name.starts_with(p)))
            .map(|a| Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size: a.size,
                sha256: a
                    .digest
                    .as_deref()
                    .and_then(|d| d.strip_prefix("sha256:"))
                    .map(str::to_ascii_lowercase),
            })
    });
    Some(Release {
        title: latest.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("mclaunch v{version}")),
        notes: latest.body.clone().unwrap_or_default(),
        page: if latest.html_url.is_empty() { releases_page() } else { latest.html_url.clone() },
        version,
        asset,
    })
}

/// The newest of the Latest release and the published releases: updates
/// always go straight to the newest version, never one release at a time
/// (even when GitHub's Latest marker or its cache is a step behind).
/// Releases whose tags aren't version numbers only count when they are the
/// Latest one.
pub fn pick<'a>(latest: Option<&'a GhRelease>, list: &'a [GhRelease]) -> Option<&'a GhRelease> {
    let published = |r: &&GhRelease| !r.draft && !r.prerelease;
    let newest_listed = list
        .iter()
        .filter(published)
        .filter_map(|r| parse_version(&r.tag_name).map(|v| (v, r)))
        .max_by_key(|(v, _)| *v);
    match (latest.filter(published), newest_listed) {
        (Some(l), Some((v, r))) => match parse_version(&l.tag_name) {
            Some(lv) if lv >= v => Some(l),
            Some(_) => Some(r),
            // An odd tag marked Latest is what the maintainer chose.
            None => Some(l),
        },
        (Some(l), None) => Some(l),
        (None, Some((_, r))) => Some(r),
        (None, None) => None,
    }
}

async fn get_json<T: serde::de::DeserializeOwned>(http: &Http, url: &str) -> anyhow::Result<Option<T>> {
    let resp = http
        .client()
        .get(url)
        .header("Accept", "application/vnd.github+json")
        // A fresh answer, not one cached a moment before a release.
        .header("Cache-Control", "no-cache")
        .send()
        .await?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Ok(None);
    }
    if !status.is_success() {
        anyhow::bail!("GitHub answered HTTP {}", status.as_u16());
    }
    Ok(Some(resp.json().await?))
}

/// Ask GitHub for the newest release; `Some` when it is an update.
pub async fn check(http: &Http) -> anyhow::Result<Option<Release>> {
    if http.is_offline() {
        anyhow::bail!("offline mode is on");
    }
    let api = releases_api();
    let (latest_url, list_url) = (format!("{api}/latest"), format!("{api}?per_page=30"));
    let (latest, list) = tokio::join!(
        get_json::<GhRelease>(http, &latest_url),
        get_json::<Vec<GhRelease>>(http, &list_url),
    );
    // One answer is enough; both failing is an error.
    let (latest, list) = match (latest, list) {
        (Err(e), Err(_)) => return Err(e),
        (l, r) => (l.ok().flatten(), r.ok().flatten().unwrap_or_default()),
    };
    Ok(pick(latest.as_ref(), &list).and_then(|r| offer(r, LAUNCHER_VERSION, platform_prefix())))
}

// ------------------------------------------------------------ download

/// Download the release file, check it, and return the program inside.
pub async fn download(http: &Http, asset: &Asset, progress: &ProgressFn) -> anyhow::Result<Vec<u8>> {
    use futures::StreamExt;
    if http.is_offline() {
        anyhow::bail!("offline mode is on");
    }
    let resp = http.client().get(&asset.url).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("download failed: HTTP {}", resp.status().as_u16());
    }
    let total = resp.content_length().unwrap_or(asset.size);
    let mut bytes = Vec::with_capacity(total as usize);
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        bytes.extend_from_slice(&chunk?);
        progress(Progress {
            stage: format!("Downloading {}", asset.name),
            bytes_done: bytes.len() as u64,
            bytes_total: total,
            ..Default::default()
        });
    }
    verify(&bytes, asset)?;
    progress(Progress::stage("Unpacking"));
    let name = asset.name.clone();
    tokio::task::spawn_blocking(move || extract(&bytes, &name)).await?
}

fn verify(bytes: &[u8], asset: &Asset) -> anyhow::Result<()> {
    if asset.size > 0 && bytes.len() as u64 != asset.size {
        anyhow::bail!(
            "the download is {} bytes, expected {}; try again",
            bytes.len(),
            asset.size
        );
    }
    if let Some(want) = &asset.sha256 {
        let got = format!("{:x}", sha2::Sha256::digest(bytes));
        if &got != want {
            anyhow::bail!("the download is damaged (SHA-256 does not match); try again");
        }
    }
    Ok(())
}

/// The program file inside a release archive.
pub fn extract(bytes: &[u8], archive_name: &str) -> anyhow::Result<Vec<u8>> {
    use std::io::Read;
    let exe = if archive_name.ends_with(".zip") { "mclaunch.exe" } else { "mclaunch" };
    let mut out = Vec::new();
    if archive_name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        let idx = (0..zip.len())
            .find(|&i| {
                zip.by_index(i)
                    .map(|f| f.name().rsplit('/').next() == Some(exe))
                    .unwrap_or(false)
            })
            .ok_or_else(|| anyhow::anyhow!("{exe} is not in {archive_name}"))?;
        zip.by_index(idx)?.read_to_end(&mut out)?;
    } else {
        let gz = flate2::read::GzDecoder::new(std::io::Cursor::new(bytes));
        let mut tar = tar::Archive::new(gz);
        let mut found = false;
        for entry in tar.entries()? {
            let mut e = entry?;
            let path = e.path()?.to_path_buf();
            if e.header().entry_type().is_file() && path.file_name().is_some_and(|n| n == exe) {
                e.read_to_end(&mut out)?;
                found = true;
                break;
            }
        }
        if !found {
            anyhow::bail!("{exe} is not in {archive_name}");
        }
    }
    if out.len() < 1024 {
        anyhow::bail!("{exe} in {archive_name} looks broken");
    }
    Ok(out)
}

// ------------------------------------------------------------ install

/// `mclaunch.exe` → `mclaunch.old.exe`, `mclaunch` → `mclaunch.old`.
fn backup_path(exe: &Path) -> PathBuf {
    let stem = exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = match exe.extension() {
        Some(ext) => format!("{stem}.old.{}", ext.to_string_lossy()),
        None => format!("{stem}.old"),
    };
    exe.with_file_name(name)
}

/// Where the program was when the launcher started.
static PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Remember where the program is. Call once at startup, before any update:
/// after the running program is renamed to `mclaunch.old`, Windows and
/// Linux report *that* name as the program's location, and restarting it
/// started the old version again.
pub fn remember_program_path() {
    if let Ok(exe) = std::env::current_exe() {
        let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
        let _ = PROGRAM.set(original_path(&exe));
    }
}

/// `mclaunch.old` → `mclaunch`, `mclaunch.old.exe` → `mclaunch.exe` (the
/// inverse of [`backup_path`]); other paths are returned as they are.
fn original_path(p: &Path) -> PathBuf {
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(stem) = name.strip_suffix(".old") {
        return p.with_file_name(stem);
    }
    if let Some((stem, ext)) = name.rsplit_once('.') {
        if let Some(stem) = stem.strip_suffix(".old") {
            return p.with_file_name(format!("{stem}.{ext}"));
        }
    }
    p.to_path_buf()
}

/// The program's path: the one remembered at startup (never the `.old`
/// name the system reports after an update renamed it).
fn current_exe() -> anyhow::Result<PathBuf> {
    if let Some(p) = PROGRAM.get() {
        return Ok(p.clone());
    }
    let exe = std::env::current_exe()?;
    Ok(original_path(&std::fs::canonicalize(&exe).unwrap_or(exe)))
}

/// Put `new_exe` in place of the program at `exe`. The old program is kept
/// as `<name>.old` (a running program can be renamed on every OS) and put
/// back if anything fails.
pub fn replace_exe(exe: &Path, new_exe: &[u8]) -> anyhow::Result<()> {
    let dir = exe.parent().ok_or_else(|| anyhow::anyhow!("no folder for {}", exe.display()))?;
    let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.new"));
    let backup = backup_path(exe);
    let write = || -> std::io::Result<()> {
        std::fs::write(&tmp, new_exe)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(())
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!(
            "cannot write in {} ({e}). Download the new version from the releases page instead.",
            dir.display()
        );
    }
    if backup.exists() {
        // The backup of the update before this one.
        let _ = std::fs::remove_file(&backup);
    }
    if let Err(e) = std::fs::rename(exe, &backup) {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("cannot move the running program aside: {e}");
    }
    if let Err(e) = std::fs::rename(&tmp, exe) {
        let _ = std::fs::rename(&backup, exe);
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("cannot put the new program in place: {e}");
    }
    Ok(())
}

/// Remove a half-written update left by a crash. The `.old` backup is kept
/// on purpose (it is how to go back), and replaced at the next update.
pub fn cleanup_old_exe() {
    if let Ok(exe) = current_exe() {
        let name = exe.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = std::fs::remove_file(exe.with_file_name(format!(".{name}.new")));
    }
}

/// Start the (new) program and close this one.
fn restart(ctx: &egui::Context) -> anyhow::Result<()> {
    let exe = current_exe()?;
    if !exe.is_file() {
        anyhow::bail!("the new program is missing at {}", exe.display());
    }
    std::process::Command::new(&exe)
        .current_dir(std::env::current_dir().unwrap_or_else(|_| exe.parent().map(Path::to_path_buf).unwrap_or_default()))
        .spawn()?;
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    Ok(())
}

// ------------------------------------------------------------ UI

#[derive(Default)]
pub struct UpdateUi {
    /// The update window is shown.
    pub open: bool,
    pub checking: bool,
    /// Newest release found by the last check.
    pub available: Option<Release>,
    /// The download/replace job.
    pub job: Option<JobId>,
    /// The new version is in place; a restart starts it.
    pub installed: Option<String>,
    pub error: Option<String>,
    /// Result of the last check, for Settings.
    pub last_result: Option<String>,
}

impl McApp {
    /// Ask GitHub for a newer version. `quiet`: the startup check, which
    /// stays silent unless there is something new (and not skipped).
    pub fn check_launcher_update(&mut self, quiet: bool) {
        if self.update_ui.checking {
            return;
        }
        if self.config.offline_mode {
            if !quiet {
                self.toast(ToastKind::Info, "Offline mode is on");
            }
            return;
        }
        self.update_ui.checking = true;
        let http = self.services().http.clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            let res = check(&http).await;
            b.apply(move |app| {
                app.update_ui.checking = false;
                match res {
                    Ok(Some(r)) => {
                        let skipped = app.config.skipped_launcher_version == r.version;
                        app.update_ui.last_result = Some(format!("v{} is available", r.version));
                        if !quiet || !skipped {
                            app.update_ui.open = true;
                            app.update_ui.error = None;
                        }
                        app.update_ui.available = Some(r);
                    }
                    Ok(None) => {
                        app.update_ui.available = None;
                        app.update_ui.last_result =
                            Some(format!("v{LAUNCHER_VERSION} is the latest version"));
                        if !quiet {
                            app.toast(ToastKind::Success, format!("mclaunch v{LAUNCHER_VERSION} is up to date"));
                        }
                    }
                    Err(e) => {
                        tracing::info!(error = %format!("{e:#}"), "update check failed");
                        app.update_ui.last_result = Some(format!("Could not check: {e}"));
                        if !quiet {
                            app.toast(ToastKind::Error, format!("Could not check for updates: {e}"));
                        }
                    }
                }
            });
        });
    }

    /// Download the new version and put it in place (only on request).
    fn install_launcher_update(&mut self) {
        let Some(found) = self.update_ui.available.clone() else { return };
        if found.asset.is_none() {
            return;
        }
        self.update_ui.error = None;
        let job = self.backend.job("Updating mclaunch", move |j| async move {
            // Ask again now: if a newer release came out since the check
            // (the launcher may have been open a while), install that one,
            // so updating never goes one release at a time.
            (j.progress)(Progress::stage("Looking for the newest version"));
            let r = match check(&j.services.http).await {
                Ok(Some(newer)) if newer.asset.is_some() => newer,
                _ => found,
            };
            let asset = r.asset.clone().expect("checked above");
            let shown = r.clone();
            j.backend.apply(move |app| app.update_ui.available = Some(shown));
            let res = async {
                let exe_bytes = download(&j.services.http, &asset, &j.progress).await?;
                (j.progress)(Progress::stage("Replacing the program"));
                tokio::task::spawn_blocking(move || replace_exe(&current_exe()?, &exe_bytes)).await?
            }
            .await;
            let version = r.version.clone();
            let err = res.as_ref().err().map(|e| format!("{e:#}"));
            j.backend.apply(move |app| {
                app.update_ui.job = None;
                match err {
                    None => app.update_ui.installed = Some(version),
                    Some(e) => app.update_ui.error = Some(e),
                }
                app.update_ui.open = true;
            });
            res?;
            Ok(JobDone::msg(format!("mclaunch v{} is installed; restart to use it", r.version)))
        });
        self.update_ui.job = Some(job);
    }
}

/// The "new version available" window.
pub fn dialog(app: &mut McApp, ctx: &egui::Context) {
    if !app.update_ui.open {
        return;
    }
    let pal = app.pal;
    let Some(r) = app.update_ui.available.clone() else {
        app.update_ui.open = false;
        return;
    };
    #[derive(PartialEq)]
    enum Act {
        None,
        Update,
        Page,
        Skip,
        Later,
        Restart,
    }
    let mut act = Act::None;
    let running = app.game.is_some();
    egui::Window::new("Launcher update")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(480.0);
            if let Some(v) = &app.update_ui.installed {
                ui.label(RichText::new(format!("✔ mclaunch v{v} is installed")).strong().color(pal.accent));
                ui.label(widgets::dim(
                    "Restart the launcher to use it. The previous version is kept next to it as a backup (mclaunch.old).",
                    &pal,
                ));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let restart = ui.add_enabled(!running, widgets::accent_button_widget(&pal, "⟳ Restart now"));
                    if restart.on_disabled_hover_text("Close the game first").clicked() {
                        act = Act::Restart;
                    }
                    if ui.button("Later").clicked() {
                        act = Act::Later;
                    }
                });
                return;
            }
            ui.label(RichText::new(format!("{} is available", r.title)).strong().size(16.0));
            ui.label(widgets::dim(format!("You have v{LAUNCHER_VERSION}. Do you want to update?"), &pal));
            ui.add_space(6.0);
            if !r.notes.trim().is_empty() {
                egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                    ui.label(widgets::dim(r.notes.trim(), &pal));
                });
                ui.add_space(6.0);
            }
            if let Some(e) = &app.update_ui.error {
                ui.label(RichText::new(format!("Update failed: {e}")).color(pal.danger));
                ui.add_space(6.0);
            }
            if let Some(job) = app.update_ui.job {
                crate::app::job_bar(&app.jobs, &pal, ui, job, ui.available_width());
                return;
            }
            ui.horizontal(|ui| {
                match &r.asset {
                    Some(a) => {
                        let size = if a.size > 0 { format!(" ({:.1} MB)", a.size as f64 / 1_048_576.0) } else { String::new() };
                        if widgets::accent_button(ui, &pal, &format!("⬇ Update now{size}")).clicked() {
                            act = Act::Update;
                        }
                    }
                    None => {
                        ui.label(widgets::dim("No download for this computer in that release.", &pal));
                    }
                }
                if ui.button("Release page").clicked() {
                    act = Act::Page;
                }
                if ui.button("Skip this version").clicked() {
                    act = Act::Skip;
                }
                if ui.button("Not now").clicked() {
                    act = Act::Later;
                }
            });
            ui.add_space(4.0);
            ui.label(widgets::dim(
                "Nothing is downloaded unless you click Update now.",
                &pal,
            ));
        });
    match act {
        Act::None => {}
        Act::Update => app.install_launcher_update(),
        Act::Page => {
            if let Err(e) = open::that_detached(&r.page) {
                app.toast(ToastKind::Error, format!("Cannot open {}: {e}", r.page));
            }
        }
        Act::Skip => {
            app.config.skipped_launcher_version = r.version.clone();
            app.save_config();
            app.update_ui.open = false;
        }
        Act::Later => app.update_ui.open = false,
        Act::Restart => {
            if let Err(e) = restart(ctx) {
                app.toast(ToastKind::Error, format!("Could not restart: {e}. Start mclaunch again yourself."));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, assets: &[&str]) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            name: Some(format!("mclaunch {tag}")),
            body: Some("notes".into()),
            html_url: format!("https://example.invalid/{tag}"),
            draft: false,
            prerelease: false,
            assets: assets
                .iter()
                .map(|n| GhAsset {
                    name: n.to_string(),
                    browser_download_url: format!("https://example.invalid/{n}"),
                    size: 10,
                    digest: Some("sha256:ABCD".into()),
                })
                .collect(),
        }
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.1.7"), Some((1, 1, 7, 0)));
        assert_eq!(parse_version("1.2"), Some((1, 2, 0, 0)));
        assert_eq!(parse_version("v1.2.3-beta"), None);
        assert_eq!(parse_version("v1.2.0-hotfix"), Some((1, 2, 0, 1)));
        assert_eq!(parse_version("1.2.0-hotfix2"), Some((1, 2, 0, 2)));
        assert!(parse_version("v1.2.0-hotfix") > parse_version("v1.2.0"));
        assert!(parse_version("v1.2.0-hotfix") < parse_version("v1.2.1"));
        assert_eq!(parse_version("latest"), None);
        assert!(parse_version("v1.1.10") > parse_version("v1.1.9"));
    }

    #[test]
    fn picks_the_newest_release() {
        let l121 = rel("v1.2.1", &[]);
        let list = vec![rel("v1.2.3", &[]), rel("v1.2.2", &[]), l121.clone(), rel("v1.2.0-hotfix", &[])];
        // GitHub's Latest marker a step behind: still the newest.
        assert_eq!(pick(Some(&l121), &list).unwrap().tag_name, "v1.2.3");
        // Latest is the newest: it is used.
        let l124 = rel("v1.2.4", &[]);
        assert_eq!(pick(Some(&l124), &list).unwrap().tag_name, "v1.2.4");
        // Only one of the two answers arrived.
        assert_eq!(pick(None, &list).unwrap().tag_name, "v1.2.3");
        assert_eq!(pick(Some(&l121), &[]).unwrap().tag_name, "v1.2.1");
        // Drafts and pre-releases never count; an odd Latest tag wins.
        let mut draft = rel("v9.0.0", &[]);
        draft.draft = true;
        assert_eq!(pick(None, &[draft, rel("v1.0.0", &[])]).unwrap().tag_name, "v1.0.0");
        let odd = rel("spring-update", &[]);
        assert_eq!(pick(Some(&odd), &list).unwrap().tag_name, "spring-update");
        assert!(pick(None, &[]).is_none());
        // From 1.2.0 straight to 1.2.3, not 1.2.1.
        let r = offer(pick(Some(&l121), &list).unwrap(), "1.2.0", None).unwrap();
        assert_eq!(r.version, "1.2.3");
    }

    #[test]
    fn offers_the_latest_release_when_it_differs() {
        let p = "mclaunch-windows-x64";
        let latest = rel("v1.2.1", &["mclaunch-linux-x64-v1.2.1.tar.gz", "mclaunch-windows-x64-v1.2.1.zip"]);
        let r = offer(&latest, "1.2.0", Some(p)).unwrap();
        assert_eq!(r.version, "1.2.1");
        let a = r.asset.unwrap();
        assert_eq!(a.name, "mclaunch-windows-x64-v1.2.1.zip");
        assert_eq!(a.sha256.as_deref(), Some("abcd"));
        // Already running it: nothing to offer.
        assert!(offer(&latest, "1.2.1", Some(p)).is_none());
        // Not decided by comparing tags: an odd tag marked Latest is offered.
        let odd = rel("spring-update", &["mclaunch-windows-x64-spring.zip"]);
        let r = offer(&odd, "1.2.1", Some(p)).unwrap();
        assert_eq!(r.version, "spring-update");
        assert_eq!(r.asset.unwrap().name, "mclaunch-windows-x64-spring.zip");
        // A hotfix build is offered the release that replaced it.
        assert!(offer(&latest, "1.2.0-hotfix", Some(p)).is_some());
        // A build newer than the Latest release is not sent back.
        assert!(offer(&latest, "1.3.0", Some(p)).is_none());
        // No file for this computer: still offered (the page has it).
        assert!(offer(&latest, "1.2.0", Some("mclaunch-macos-intel")).unwrap().asset.is_none());
        let mut draft = latest.clone();
        draft.draft = true;
        assert!(offer(&draft, "1.2.0", Some(p)).is_none());
    }

    #[test]
    fn v1_3_0_is_offered_the_hotfix() {
        let p = "mclaunch-macos-intel";
        let hotfix = rel(
            "v1.3.0-hotfix",
            &["mclaunch-macos-intel-v1.3.0-hotfix.tar.gz", "mclaunch-windows-x64-v1.3.0-hotfix.zip"],
        );
        assert!(parse_version("1.3.0-hotfix") > parse_version("1.3.0"));
        // Picked over v1.3.0 even if GitHub's Latest marker still says 1.3.0.
        let list = vec![hotfix.clone(), rel("v1.3.0", &[]), rel("v1.2.7", &[])];
        assert_eq!(pick(Some(&list[1]), &list).unwrap().tag_name, "v1.3.0-hotfix");
        let r = offer(&hotfix, "1.3.0", Some(p)).unwrap();
        assert_eq!(r.version, "1.3.0-hotfix");
        assert_eq!(r.asset.unwrap().name, "mclaunch-macos-intel-v1.3.0-hotfix.tar.gz");
        // Older versions go straight to it; the hotfix itself is not offered again.
        assert!(offer(&hotfix, "1.2.7", Some(p)).is_some());
        assert!(offer(&hotfix, "1.3.0-hotfix", Some(p)).is_none());
    }

    fn tar_gz(name: &str, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let gz = flate2::write::GzEncoder::new(&mut out, flate2::Compression::fast());
            let mut t = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append_data(&mut h, name, data).unwrap();
            t.into_inner().unwrap().finish().unwrap();
        }
        out
    }

    #[test]
    fn extracts_and_verifies() {
        let exe = vec![7u8; 4096];
        let tgz = tar_gz("mclaunch", &exe);
        assert_eq!(extract(&tgz, "mclaunch-linux-x64-v1.2.0.tar.gz").unwrap(), exe);
        assert!(extract(&tar_gz("other", &exe), "x.tar.gz").is_err());

        let mut zip_bytes = std::io::Cursor::new(Vec::new());
        {
            use std::io::Write;
            let mut z = zip::ZipWriter::new(&mut zip_bytes);
            z.start_file("mclaunch.exe", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&exe).unwrap();
            z.finish().unwrap();
        }
        let zip_bytes = zip_bytes.into_inner();
        assert_eq!(extract(&zip_bytes, "mclaunch-windows-x64-v1.2.0.zip").unwrap(), exe);

        let good = format!("{:x}", sha2::Sha256::digest(&tgz));
        let asset = |size, sha: Option<String>| Asset { name: "a".into(), url: String::new(), size, sha256: sha };
        assert!(verify(&tgz, &asset(tgz.len() as u64, Some(good.clone()))).is_ok());
        assert!(verify(&tgz, &asset(1, Some(good))).is_err());
        assert!(verify(&tgz, &asset(0, Some("00".into()))).is_err());
        assert!(verify(&tgz, &asset(0, None)).is_ok());
    }

    #[test]
    fn restart_path_is_never_the_old_program() {
        assert_eq!(original_path(Path::new("/a/mclaunch.old")), Path::new("/a/mclaunch"));
        assert_eq!(original_path(Path::new("C:/a/mclaunch.old.exe")), Path::new("C:/a/mclaunch.exe"));
        assert_eq!(original_path(Path::new("/a/mclaunch")), Path::new("/a/mclaunch"));
        assert_eq!(original_path(Path::new("/a/mclaunch.exe")), Path::new("/a/mclaunch.exe"));
        for p in ["/a/mclaunch", "C:/a/mclaunch.exe"] {
            assert_eq!(original_path(&backup_path(Path::new(p))), Path::new(p));
        }
    }

    /// The real case: the running program is renamed by the update, then
    /// the launcher restarts. Linux reports the renamed path; the remembered
    /// path must still point at the new program.
    #[cfg(target_os = "linux")]
    #[test]
    fn running_program_renamed_then_restarted() {
        let d = tempfile::tempdir().unwrap();
        let prog = d.path().join("mclaunch");
        std::fs::copy("/bin/sleep", &prog).unwrap();
        let mut child = std::process::Command::new(&prog).arg("5").spawn().unwrap();
        let exe_link = format!("/proc/{}/exe", child.id());
        replace_exe(&prog, b"new program").unwrap();
        let reported = std::fs::read_link(&exe_link).unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(reported.to_string_lossy().ends_with("mclaunch.old"), "{reported:?}");
        let restart = original_path(&reported);
        assert_eq!(restart, prog);
        assert_eq!(std::fs::read(&restart).unwrap(), b"new program");
    }

    #[test]
    fn replaces_the_program_and_keeps_a_backup() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("mclaunch");
        std::fs::write(&exe, b"old").unwrap();
        replace_exe(&exe, b"new").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert_eq!(std::fs::read(d.path().join("mclaunch.old")).unwrap(), b"old");
        replace_exe(&exe, b"newer").unwrap();
        assert_eq!(std::fs::read(d.path().join("mclaunch.old")).unwrap(), b"new");
        assert!(!d.path().join(".mclaunch.new").exists());
        assert_eq!(backup_path(Path::new("a/mclaunch.exe")), Path::new("a/mclaunch.old.exe"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&exe).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "executable");
        }
    }

    /// Full check + download + extract against a local fake GitHub.
    #[tokio::test]
    async fn check_and_download_from_a_local_server() {
        let exe = vec![9u8; 5000];
        let prefix = platform_prefix().unwrap_or("mclaunch-linux-x64");
        let archive_name = asset_name(prefix, "99.0.0");
        let archive = if archive_name.ends_with(".zip") {
            let mut c = std::io::Cursor::new(Vec::new());
            {
                use std::io::Write;
                let mut z = zip::ZipWriter::new(&mut c);
                z.start_file("mclaunch.exe", zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(&exe).unwrap();
                z.finish().unwrap();
            }
            c.into_inner()
        } else {
            tar_gz("mclaunch", &exe)
        };
        let sha = format!("{:x}", sha2::Sha256::digest(&archive));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let json = serde_json::json!({
            "tag_name": "v99.0.0", "name": "mclaunch v99.0.0", "body": "big update",
            "html_url": "", "draft": false, "prerelease": false,
            "assets": [{"name": archive_name, "browser_download_url": format!("http://{addr}/file"),
                        "size": archive.len(), "digest": format!("sha256:{sha}")}]
        })
        .to_string();
        let archive2 = archive.clone();
        tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            loop {
                let (mut s, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = s.read(&mut buf).await.unwrap();
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let body: Vec<u8> = if req.starts_with("GET /file") {
                    archive2.clone()
                } else if req.starts_with("GET /releases/latest") {
                    json.clone().into_bytes()
                } else {
                    format!("[{json}]").into_bytes()
                };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                s.write_all(head.as_bytes()).await.unwrap();
                s.write_all(&body).await.unwrap();
            }
        });
        let http = Http::new(false).unwrap();
        let latest: GhRelease = http
            .get_json(&format!("http://{addr}/releases/latest"))
            .await
            .unwrap();
        let r = offer(&latest, LAUNCHER_VERSION, Some(prefix)).unwrap();
        assert_eq!(r.version, "99.0.0");
        let got = download(&http, r.asset.as_ref().unwrap(), &mclaunch_core::progress::noop_progress())
            .await
            .unwrap();
        assert_eq!(got, exe);
    }
}
