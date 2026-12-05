//! One-click Eclipse Temurin installs from the Adoptium API.
//!
//! The archive for the host OS and architecture is downloaded into `java/`
//! as `temurin-<major>-<arch>.zip` (or `.tar.gz`). It is checked against
//! Adoptium's size and SHA-256 first. The normal `java/` scan then extracts
//! and detects it like any other archive the user dropped there.

use std::path::PathBuf;

use futures::StreamExt;
use mclaunch_core::{LauncherPaths, Progress, ProgressFn};
use mclaunch_safety::SafePath;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::{io_err, DownloadError, Http, Result};

pub const API: &str = "https://api.adoptium.net/v3";

/// Adoptium's name for the host OS: `windows`, `mac` or `linux`.
pub fn adoptium_os() -> &'static str {
    match mclaunch_core::platform::os_name() {
        "windows" => "windows",
        "osx" => "mac",
        _ => "linux",
    }
}

/// Adoptium's name for the host architecture.
pub fn adoptium_arch() -> &'static str {
    match mclaunch_core::platform::os_arch() {
        "x86_64" => "x64",
        "arm64" => "aarch64",
        "x86" => "x32",
        "arm32" => "arm",
        other => other,
    }
}

/// Human label for the host, e.g. `Windows x64`.
pub fn host_label() -> String {
    let os = match adoptium_os() {
        "windows" => "Windows",
        "mac" => "macOS",
        _ => "Linux",
    };
    format!("{os} {}", adoptium_arch())
}

/// Temurin major version to install for a Minecraft that needs `required`.
/// Java 16 is end-of-life; 17 runs everything that asks for 16.
pub fn install_major_for(required: u32) -> u32 {
    if required == 16 {
        17
    } else {
        required
    }
}

/// File name used in `java/` for a Temurin archive.
pub fn archive_file_name(major: u32, arch: &str, package_name: &str) -> String {
    let ext = if package_name.to_ascii_lowercase().ends_with(".zip") {
        "zip"
    } else {
        "tar.gz"
    };
    format!("temurin-{major}-{arch}.{ext}")
}

/// Is this `java/` file one that the Temurin installer wrote?
pub fn is_temurin_archive(file_name: &str) -> bool {
    file_name.starts_with("temurin-")
        && (file_name.ends_with(".zip") || file_name.ends_with(".tar.gz"))
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Releases {
    #[serde(default)]
    pub available_releases: Vec<u32>,
    #[serde(default)]
    pub available_lts_releases: Vec<u32>,
    #[serde(default)]
    pub most_recent_lts: u32,
}

/// Feature versions Adoptium offers.
pub async fn available_releases(http: &Http) -> Result<Releases> {
    http.get_json(&format!("{API}/info/available_releases")).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemurinPackage {
    pub major: u32,
    /// e.g. `21.0.5+11`.
    pub version: String,
    /// Adoptium architecture of the build (`x64`, `aarch64`, …).
    pub arch: String,
    /// `jre` or `jdk`.
    pub image_type: String,
    pub name: String,
    pub link: String,
    pub sha256: String,
    pub size: u64,
    /// An x64 build used on an ARM host (Windows on ARM / Rosetta).
    pub emulated: bool,
}

#[derive(Deserialize)]
struct Asset {
    binary: Binary,
    #[serde(default)]
    version: AssetVersion,
}

#[derive(Deserialize)]
struct Binary {
    architecture: String,
    image_type: String,
    package: Package,
}

#[derive(Deserialize)]
struct Package {
    name: String,
    link: String,
    checksum: String,
    size: u64,
}

#[derive(Deserialize, Default)]
struct AssetVersion {
    #[serde(default)]
    semver: String,
    #[serde(default)]
    openjdk_version: String,
}

fn assets_url(major: u32, arch: &str, image: &str, os: &str) -> String {
    format!(
        "{API}/assets/latest/{major}/hotspot?architecture={arch}&image_type={image}&os={os}&vendor=eclipse"
    )
}

fn pick_asset(assets: Vec<Asset>, major: u32, emulated: bool) -> Option<TemurinPackage> {
    assets
        .into_iter()
        .find(|a| {
            let n = a.binary.package.name.to_ascii_lowercase();
            n.ends_with(".zip") || n.ends_with(".tar.gz")
        })
        .map(|a| TemurinPackage {
            major,
            version: if a.version.semver.is_empty() {
                a.version.openjdk_version
            } else {
                a.version.semver
            },
            arch: a.binary.architecture,
            image_type: a.binary.image_type,
            name: a.binary.package.name,
            link: a.binary.package.link,
            sha256: a.binary.package.checksum.to_ascii_lowercase(),
            size: a.binary.package.size,
            emulated,
        })
}

/// The best Temurin build of `major` for this computer: a JRE for the host
/// architecture, else a JDK. On ARM Windows/macOS, where some versions (e.g.
/// Java 8) have no native build, the x64 build is used through emulation.
pub async fn find_package(http: &Http, major: u32) -> Result<TemurinPackage> {
    let os = adoptium_os();
    let host = adoptium_arch();
    let mut tries: Vec<(&str, bool)> = vec![(host, false)];
    if host == "aarch64" && (os == "windows" || os == "mac") {
        tries.push(("x64", true));
    }
    for (arch, emulated) in tries {
        for image in ["jre", "jdk"] {
            let url = assets_url(major, arch, image, os);
            let assets: Vec<Asset> = match http.get_json(&url).await {
                Ok(a) => a,
                // 404 = no such build; try the next combination.
                Err(DownloadError::Status { status: 404, .. }) => continue,
                Err(e) => return Err(e),
            };
            if let Some(p) = pick_asset(assets, major, emulated) {
                return Ok(p);
            }
        }
    }
    Err(DownloadError::Other(format!(
        "Adoptium has no Temurin {major} build for {}",
        host_label()
    )))
}

#[derive(Debug, Clone)]
pub struct InstalledTemurin {
    pub package: TemurinPackage,
    /// File name inside `java/`.
    pub file_name: String,
}

/// Download Temurin `major` into `java/`. Blocking work is avoided: the
/// file is streamed to disk while it is hashed. Run a `java/` scan afterwards
/// to extract and detect it.
pub async fn install(
    http: &Http,
    paths: &LauncherPaths,
    safe: &SafePath,
    major: u32,
    progress: &ProgressFn,
) -> Result<InstalledTemurin> {
    progress(Progress::stage(format!("Looking up Temurin {major}")));
    let package = find_package(http, major).await?;
    tracing::info!(
        major,
        version = %package.version,
        arch = %package.arch,
        name = %package.name,
        "installing Temurin"
    );
    let java_dir = paths.java_dir();
    safe.create_dir_all(&java_dir)?;
    let file_name = archive_file_name(major, &package.arch, &package.name);
    let dest = java_dir.join(&file_name);
    let part: PathBuf = java_dir.join(format!(".{file_name}.part"));
    let part_real = safe.check_modify(&part)?;

    let resp = http.get(&package.link).await?;
    let mut stream = resp.bytes_stream();
    let mut file = tokio::fs::File::create(&part_real)
        .await
        .map_err(io_err(&part))?;
    let mut hasher = Sha256::new();
    let mut done: u64 = 0;
    let stage = format!("Downloading Temurin {} ({})", package.version, package.arch);
    let result: Result<()> = async {
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|source| DownloadError::Network {
                url: package.link.clone(),
                source,
            })?;
            hasher.update(&chunk);
            file.write_all(&chunk).await.map_err(io_err(&part))?;
            done += chunk.len() as u64;
            progress(Progress {
                stage: stage.clone(),
                bytes_done: done,
                bytes_total: package.size,
                ..Default::default()
            });
        }
        file.flush().await.map_err(io_err(&part))?;
        drop(file);
        if package.size > 0 && done != package.size {
            return Err(DownloadError::Size {
                path: part.clone(),
                expected: package.size,
                actual: done,
            });
        }
        let actual = hex::encode(hasher.finalize());
        if !package.sha256.is_empty() && actual != package.sha256 {
            return Err(DownloadError::Checksum {
                path: part.clone(),
                expected: package.sha256.clone(),
                actual,
            });
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        let _ = safe.remove_file(&part);
        return Err(e);
    }
    safe.rename(&part, &dest)?;
    Ok(InstalledTemurin { package, file_name })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(
            archive_file_name(21, "x64", "OpenJDK21U-jre_x64_windows_hotspot_21.0.5_11.zip"),
            "temurin-21-x64.zip"
        );
        assert_eq!(
            archive_file_name(8, "aarch64", "OpenJDK8U-jre_aarch64_linux_hotspot_8u432b06.tar.gz"),
            "temurin-8-aarch64.tar.gz"
        );
        assert!(is_temurin_archive("temurin-17-x64.zip"));
        assert!(!is_temurin_archive("17.zip"));
        assert_eq!(install_major_for(16), 17);
        assert_eq!(install_major_for(8), 8);
        assert_eq!(install_major_for(25), 25);
    }

    #[test]
    fn parses_assets() {
        let json = r#"[{"binary":{"architecture":"x64","image_type":"jre",
            "package":{"name":"OpenJDK21U-jre_x64_windows_hotspot_21.0.5_11.zip",
            "link":"https://example.invalid/a.zip","checksum":"ABCD","size":42}},
            "version":{"semver":"21.0.5+11.0.LTS","openjdk_version":"21.0.5+11-LTS"}}]"#;
        let assets: Vec<Asset> = serde_json::from_str(json).unwrap();
        let p = pick_asset(assets, 21, false).unwrap();
        assert_eq!(p.sha256, "abcd");
        assert_eq!(p.size, 42);
        assert_eq!(p.version, "21.0.5+11.0.LTS");
    }

    #[tokio::test]
    #[ignore]
    async fn finds_live_packages() {
        let http = Http::new(false).unwrap();
        for major in [8, 17, 21, 25] {
            let p = find_package(&http, major).await.unwrap();
            assert!(p.link.starts_with("https://"), "{p:?}");
            assert_eq!(p.sha256.len(), 64);
        }
    }
}
