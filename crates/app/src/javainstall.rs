//! One-click Temurin installs (Java tab) and automatic installs at launch.

use mclaunch_core::ProgressFn;
use mclaunch_download::temurin::{self, InstalledTemurin};
use mclaunch_java::{JavaManager, JavaPick, JavaRuntime, ScanReport};

use crate::app::{McApp, ToastKind};
use crate::backend::{JobDone, Services};

/// Download Temurin `major` into `java/`, then scan `java/` so it is
/// extracted and detected. Fails if the new archive did not yield a runtime.
pub async fn install_and_scan(
    svc: &Services,
    major: u32,
    include_system: bool,
    progress: &ProgressFn,
) -> anyhow::Result<(InstalledTemurin, ScanReport)> {
    let installed = temurin::install(&svc.http, &svc.paths, &svc.safe, major, progress).await?;
    let (paths, safe, p2) = (svc.paths.clone(), svc.safe.clone(), progress.clone());
    let report = tokio::task::spawn_blocking(move || {
        JavaManager::new(paths, safe).scan(include_system, false, &p2)
    })
    .await
    .map_err(|e| anyhow::anyhow!("java scan crashed: {e}"))?;
    if let Some(err) = report
        .errors
        .iter()
        .find(|e| e.file_name == installed.file_name)
    {
        anyhow::bail!("{}: {}", err.file_name, err.message);
    }
    Ok((installed, report))
}

/// Used by the launch job: if no runtime fits `required`, install Temurin
/// and return the new runtime list plus a note for the log.
pub async fn ensure_for_launch(
    svc: &Services,
    runtimes: &[JavaRuntime],
    required: u32,
    mc_version: &str,
    include_system: bool,
    progress: &ProgressFn,
) -> anyhow::Result<Option<(ScanReport, String)>> {
    if !matches!(
        mclaunch_java::pick_runtime(runtimes, required, mc_version),
        JavaPick::Missing(_)
    ) {
        return Ok(None);
    }
    if svc.http.is_offline() {
        // Let the normal "needs Java N" message explain it.
        return Ok(None);
    }
    let major = temurin::install_major_for(required);
    let (installed, report) = install_and_scan(svc, major, include_system, progress).await?;
    let p = &installed.package;
    let note = format!(
        "Installed Temurin {} ({} {}{}) into java/{} for Minecraft {mc_version}",
        p.version,
        p.image_type.to_uppercase(),
        p.arch,
        if p.emulated { ", runs through x64 emulation" } else { "" },
        installed.file_name
    );
    Ok(Some((report, note)))
}

impl McApp {
    /// Java tab: install Temurin `major` with one click.
    pub fn install_temurin(&mut self, major: u32) {
        if self.config.offline_mode {
            self.toast(
                ToastKind::Error,
                "Offline mode is on: turn it off in Settings to download Java",
            );
            return;
        }
        if !self.java_installing.insert(major) {
            return;
        }
        let include_system = self.config.use_system_java;
        self.backend
            .job(format!("Installing Temurin {major}"), move |j| async move {
                let res = install_and_scan(&j.services, major, include_system, &j.progress).await;
                j.backend.apply(move |app| {
                    app.java_installing.remove(&major);
                });
                let (installed, report) = res?;
                let p = installed.package;
                let msg = format!(
                    "Temurin {} installed ({} {}{})",
                    p.version,
                    p.image_type.to_uppercase(),
                    p.arch,
                    if p.emulated { ", x64 emulation" } else { "" }
                );
                Ok(JobDone::msg(msg).then(move |app| {
                    app.java = report.runtimes;
                    app.java_errors = report.errors;
                }))
            });
    }

    /// Fetch the list of Temurin versions once (Java tab dropdown).
    pub fn ensure_temurin_releases(&mut self) {
        if self.temurin_releases_requested || self.config.offline_mode {
            return;
        }
        self.temurin_releases_requested = true;
        let svc = self.services().clone();
        let b = self.backend.clone();
        self.backend.spawn(async move {
            match temurin::available_releases(&svc.http).await {
                Ok(r) => b.apply(move |app| app.temurin_releases = Some(r)),
                Err(e) => tracing::warn!(error = %e, "could not list Temurin releases"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;

    /// Downloads real Temurin builds (network). `cargo test -p mclaunch -- --ignored temurin`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn temurin_install_end_to_end() {
        let dir = tempfile::tempdir().unwrap();
        let paths = mclaunch_core::LauncherPaths::new(dir.path().to_path_buf());
        let svc = Services {
            safe: mclaunch_safety::SafePath::new(dir.path()).unwrap(),
            paths,
            http: mclaunch_download::Http::new(false).unwrap(),
            threads: Arc::new(AtomicUsize::new(4)),
        };
        let progress: ProgressFn = Arc::new(|_| {});
        // Minecraft 1.17 asks for Java 16: Temurin 17 is installed instead.
        let none: Vec<JavaRuntime> = Vec::new();
        let (report, note) = ensure_for_launch(&svc, &none, 16, "1.17", false, &progress)
            .await
            .unwrap()
            .expect("installs");
        println!("{note}");
        assert!(report.runtimes.iter().any(|r| r.info.major == 17));
        // already satisfied: nothing to do
        assert!(ensure_for_launch(&svc, &report.runtimes, 17, "1.18", false, &progress)
            .await
            .unwrap()
            .is_none());
        let (inst, report) = install_and_scan(&svc, 8, false, &progress).await.unwrap();
        println!("{} -> {:?}", inst.file_name, report.runtimes.iter().map(|r| r.label()).collect::<Vec<_>>());
        assert!(report.runtimes.iter().any(|r| r.info.major == 8));
    }
}
