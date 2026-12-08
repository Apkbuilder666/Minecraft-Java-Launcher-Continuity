//! Project details for Browse: description, gallery, changelog and
//! dependencies, from Modrinth (always) or CurseForge (with an API key;
//! without one only what the search showed is available).

use serde_json::Value;

use crate::mods::{cf_get, ProjectRef, Source, CF_API};
use crate::{modrinth, LoaderError, Loaders, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GalleryImage {
    pub url: String,
    pub title: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub name: String,
    pub version: String,
    /// `release`, `beta` or `alpha`.
    pub channel: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    /// Markdown (Modrinth) or text converted from HTML (CurseForge).
    pub changelog: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub project: ProjectRef,
    pub required: bool,
    pub icon_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Details {
    pub title: String,
    pub author: String,
    pub summary: String,
    /// Markdown-ish text.
    pub body: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub followers: u64,
    pub license: String,
    pub categories: Vec<String>,
    pub updated: String,
    /// `(label, url)`: website, source, issues, wiki, Discord.
    pub links: Vec<(String, String)>,
    pub gallery: Vec<GalleryImage>,
    pub releases: Vec<Release>,
    pub dependencies: Vec<Dependency>,
    /// CurseForge without an API key: only the summary is known.
    pub limited: bool,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_string()
}

fn strs(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn day(d: &str) -> String {
    d.get(..10).unwrap_or(d).to_string()
}

async fn mr_get(l: &Loaders, url: &str) -> Result<Value> {
    l.http().get_json::<Value>(url).await.map_err(Into::into)
}

/// How many releases (with changelogs) are fetched.
const RELEASES: usize = 15;

pub async fn fetch(l: &Loaders, curseforge_key: Option<&str>, p: &ProjectRef) -> Result<Details> {
    match p.source {
        Source::Modrinth => modrinth_details(l, &p.id).await,
        Source::CurseForge => match curseforge_key.filter(|k| !k.trim().is_empty()) {
            Some(k) => curseforge_details(l, k, &p.id).await,
            None => Ok(Details { title: p.title.clone(), limited: true, ..Default::default() }),
        },
        Source::Local => Err(LoaderError::Failed("not a Modrinth or CurseForge project".into())),
    }
}

async fn modrinth_details(l: &Loaders, id: &str) -> Result<Details> {
    let api = modrinth::API;
    let id = crate::url_encode(id);
    let p = mr_get(l, &format!("{api}/project/{id}")).await?;
    let versions = mr_get(l, &format!("{api}/project/{id}/version")).await.unwrap_or(Value::Array(vec![]));
    let deps_info = mr_get(l, &format!("{api}/project/{id}/dependencies")).await.unwrap_or_default();
    let team = mr_get(l, &format!("{api}/project/{id}/members")).await.unwrap_or_default();

    let author = team
        .as_array()
        .and_then(|m| {
            m.iter()
                .find(|x| x.get("role").and_then(|r| r.as_str()).is_some_and(|r| r.eq_ignore_ascii_case("owner")))
                .or(m.first())
        })
        .and_then(|x| x.get("user"))
        .map(|u| s(u, "username"))
        .unwrap_or_default();

    let mut links = Vec::new();
    for (key, label) in [("source_url", "Source code"), ("issues_url", "Issues"), ("wiki_url", "Wiki"), ("discord_url", "Discord")] {
        let u = s(&p, key);
        if !u.is_empty() {
            links.push((label.to_string(), u));
        }
    }
    let mut gallery: Vec<(i64, bool, GalleryImage)> = p
        .get("gallery")
        .and_then(|g| g.as_array())
        .map(|g| {
            g.iter()
                .map(|x| {
                    let order = x.get("ordering").and_then(|o| o.as_i64()).unwrap_or(0);
                    let featured = x.get("featured").and_then(|f| f.as_bool()).unwrap_or(false);
                    let url = x.get("raw_url").and_then(|u| u.as_str()).map(str::to_string).unwrap_or_else(|| s(x, "url"));
                    (order, featured, GalleryImage { url, title: s(x, "title"), description: s(x, "description") })
                })
                .collect()
        })
        .unwrap_or_default();
    gallery.sort_by_key(|(o, f, _)| (!*f, *o));

    let vlist = versions.as_array().cloned().unwrap_or_default();
    let releases: Vec<Release> = vlist
        .iter()
        .take(RELEASES)
        .map(|v| Release {
            name: s(v, "name"),
            version: s(v, "version_number"),
            channel: s(v, "version_type"),
            date: day(&s(v, "date_published")),
            game_versions: strs(v, "game_versions"),
            loaders: strs(v, "loaders"),
            changelog: s(v, "changelog"),
        })
        .collect();

    // Dependencies of the newest version, with titles from /dependencies.
    let titles: std::collections::HashMap<String, (String, Option<String>)> = deps_info
        .get("projects")
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .map(|x| (s(x, "id"), (s(x, "title"), x.get("icon_url").and_then(|i| i.as_str()).map(str::to_string))))
                .collect()
        })
        .unwrap_or_default();
    let mut dependencies = Vec::new();
    if let Some(newest) = vlist.first() {
        for d in newest.get("dependencies").and_then(|x| x.as_array()).into_iter().flatten() {
            let kind = s(d, "dependency_type");
            if kind != "required" && kind != "optional" {
                continue;
            }
            let pid = s(d, "project_id");
            if pid.is_empty() || dependencies.iter().any(|x: &Dependency| x.project.id == pid) {
                continue;
            }
            let (title, icon) = titles.get(&pid).cloned().unwrap_or_else(|| (pid.clone(), None));
            dependencies.push(Dependency {
                project: ProjectRef { source: Source::Modrinth, id: pid, title },
                required: kind == "required",
                icon_url: icon,
            });
        }
    }
    dependencies.sort_by_key(|d| !d.required);

    Ok(Details {
        title: s(&p, "title"),
        author,
        summary: s(&p, "description"),
        body: s(&p, "body"),
        icon_url: p.get("icon_url").and_then(|x| x.as_str()).map(str::to_string),
        downloads: p.get("downloads").and_then(|x| x.as_u64()).unwrap_or(0),
        followers: p.get("followers").and_then(|x| x.as_u64()).unwrap_or(0),
        license: p.get("license").map(|lic| s(lic, "name")).filter(|n| !n.is_empty()).or_else(|| p.get("license").map(|lic| s(lic, "id"))).unwrap_or_default(),
        categories: strs(&p, "categories"),
        updated: day(&s(&p, "updated")),
        links,
        gallery: gallery.into_iter().map(|(_, _, g)| g).collect(),
        releases,
        dependencies,
        limited: false,
    })
}

async fn curseforge_details(l: &Loaders, key: &str, id: &str) -> Result<Details> {
    let m: Value = cf_get::<Value>(l, key, &format!("{CF_API}/mods/{id}")).await?;
    let m = m.get("data").cloned().unwrap_or_default();
    let body = cf_get::<Value>(l, key, &format!("{CF_API}/mods/{id}/description"))
        .await
        .ok()
        .and_then(|v| v.get("data").and_then(|d| d.as_str()).map(html_to_text))
        .unwrap_or_default();
    let files: Value = cf_get::<Value>(l, key, &format!("{CF_API}/mods/{id}/files?pageSize={RELEASES}"))
        .await
        .unwrap_or_default();
    let flist = files.get("data").and_then(|d| d.as_array()).cloned().unwrap_or_default();

    let mut releases = Vec::new();
    for (i, f) in flist.iter().enumerate() {
        let fid = f.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        // Changelogs are one request each: the newest few only.
        let changelog = if i < 5 {
            cf_get::<Value>(l, key, &format!("{CF_API}/mods/{id}/files/{fid}/changelog"))
                .await
                .ok()
                .and_then(|v| v.get("data").and_then(|d| d.as_str()).map(html_to_text))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let gv = strs(f, "gameVersions");
        let loaders_known = ["Forge", "Fabric", "Quilt", "NeoForge"];
        releases.push(Release {
            name: s(f, "displayName"),
            version: s(f, "fileName"),
            channel: match f.get("releaseType").and_then(|x| x.as_u64()) {
                Some(2) => "beta".into(),
                Some(3) => "alpha".into(),
                _ => "release".into(),
            },
            date: day(&s(f, "fileDate")),
            loaders: gv.iter().filter(|g| loaders_known.contains(&g.as_str())).map(|g| g.to_lowercase()).collect(),
            game_versions: gv.into_iter().filter(|g| !loaders_known.contains(&g.as_str())).collect(),
            changelog,
        });
    }

    // Dependencies of the newest file (relationType 3 = required, 2 = optional).
    let mut want: Vec<(u64, bool)> = Vec::new();
    if let Some(newest) = flist.first() {
        for d in newest.get("dependencies").and_then(|x| x.as_array()).into_iter().flatten() {
            let rel = d.get("relationType").and_then(|x| x.as_u64()).unwrap_or(0);
            let mid = d.get("modId").and_then(|x| x.as_u64()).unwrap_or(0);
            if (rel == 3 || rel == 2) && mid > 0 && !want.iter().any(|w| w.0 == mid) {
                want.push((mid, rel == 3));
            }
        }
    }
    let mut dependencies = Vec::new();
    if !want.is_empty() {
        let body = serde_json::json!({ "modIds": want.iter().map(|w| w.0).collect::<Vec<_>>() });
        let named: Value = match l
            .http()
            .client()
            .post(format!("{CF_API}/mods"))
            .header("x-api-key", key.trim())
            .json(&body)
            .send()
            .await
        {
            Ok(r) => r.json().await.unwrap_or_default(),
            Err(_) => Value::Null,
        };
        let list = named.get("data").and_then(|d| d.as_array()).cloned().unwrap_or_default();
        for (mid, required) in want {
            let info = list.iter().find(|x| x.get("id").and_then(|i| i.as_u64()) == Some(mid));
            dependencies.push(Dependency {
                project: ProjectRef {
                    source: Source::CurseForge,
                    id: mid.to_string(),
                    title: info.map(|x| s(x, "name")).unwrap_or_else(|| format!("Project {mid}")),
                },
                required,
                icon_url: info.and_then(|x| x.get("logo")).map(|lg| s(lg, "thumbnailUrl")).filter(|u| !u.is_empty()),
            });
        }
        dependencies.sort_by_key(|d| !d.required);
    }

    let links_obj = m.get("links").cloned().unwrap_or_default();
    let mut links = Vec::new();
    for (k, label) in [("sourceUrl", "Source code"), ("issuesUrl", "Issues"), ("wikiUrl", "Wiki")] {
        let u = s(&links_obj, k);
        if !u.is_empty() {
            links.push((label.to_string(), u));
        }
    }
    Ok(Details {
        title: s(&m, "name"),
        author: m.get("authors").and_then(|a| a.as_array()).and_then(|a| a.first()).map(|a| s(a, "name")).unwrap_or_default(),
        summary: s(&m, "summary"),
        body,
        icon_url: m.get("logo").map(|lg| s(lg, "thumbnailUrl")).filter(|u| !u.is_empty()),
        downloads: m.get("downloadCount").and_then(|x| x.as_f64()).unwrap_or(0.0) as u64,
        followers: m.get("thumbsUpCount").and_then(|x| x.as_u64()).unwrap_or(0),
        license: String::new(),
        categories: m
            .get("categories")
            .and_then(|c| c.as_array())
            .map(|c| c.iter().map(|x| s(x, "name")).filter(|n| !n.is_empty()).collect())
            .unwrap_or_default(),
        updated: day(&s(&m, "dateModified")),
        links,
        gallery: m
            .get("screenshots")
            .and_then(|g| g.as_array())
            .map(|g| g.iter().map(|x| GalleryImage { url: s(x, "url"), title: s(x, "title"), description: s(x, "description") }).collect())
            .unwrap_or_default(),
        releases,
        dependencies,
        limited: false,
    })
}

/// Turn description/changelog HTML into simple markdown-ish text:
/// headings, list items, paragraphs, links' text, entities decoded.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(j) = rest[i..].find('>') else {
            rest = "";
            break;
        };
        let tag = rest[i + 1..i + j].trim().to_ascii_lowercase();
        let name: String = tag.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        let closing = tag.starts_with('/');
        match (name.as_str(), closing) {
            ("br", _) => out.push('\n'),
            ("p" | "div" | "ul" | "ol" | "table" | "tr", _) => out.push_str("\n\n"),
            ("h1" | "h2", false) => out.push_str("\n\n# "),
            ("h3" | "h4" | "h5" | "h6", false) => out.push_str("\n\n## "),
            ("h1" | "h2" | "h3" | "h4" | "h5" | "h6", true) => out.push_str("\n\n"),
            ("li", false) => out.push_str("\n- "),
            ("strong" | "b", _) => out.push_str("**"),
            ("hr", _) => out.push_str("\n\n---\n\n"),
            _ => {}
        }
        rest = &rest[i + j + 1..];
    }
    out.push_str(rest);
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'");
    // Squash runs of blank lines and trailing spaces.
    let mut lines: Vec<&str> = Vec::new();
    for l in decoded.lines().map(str::trim_end) {
        if l.trim().is_empty() && lines.last().is_none_or(|p| p.trim().is_empty()) {
            continue;
        }
        lines.push(l);
    }
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_becomes_text() {
        let t = html_to_text("<h2>Features</h2><ul><li>Fast &amp; light</li><li><a href=\"x\">Link</a></li></ul><p>Done.<br>Next</p>");
        assert_eq!(t, "# Features\n\n- Fast & light\n- Link\n\nDone.\nNext");
        assert_eq!(html_to_text("plain"), "plain");
    }

    /// Needs the internet.
    #[tokio::test]
    #[ignore]
    async fn live_modrinth_details() {
        let d = tempfile::tempdir().unwrap();
        let paths = mclaunch_core::LauncherPaths::new(d.path());
        let safe = mclaunch_safety::SafePath::new(d.path()).unwrap();
        let http = mclaunch_download::Http::new(false).unwrap();
        let l = Loaders::new(mclaunch_download::Installer::new(paths, safe, http, 4));
        let p = ProjectRef { source: Source::Modrinth, id: "sodium".into(), title: "Sodium".into() };
        let det = fetch(&l, None, &p).await.unwrap();
        println!("{} by {} — {} releases, {} images, deps {:?}", det.title, det.author, det.releases.len(), det.gallery.len(), det.dependencies);
        assert_eq!(det.title, "Sodium");
        assert!(!det.body.is_empty());
        assert!(!det.releases.is_empty());
    }
}
