//! Community game modes (experimental): OneBlock, Skyblock, AcidIsland,
//! Lucky Block, Bingo, UHC, Parkour, SkyWars, BedWars, Caves-only and
//! Ocean-only, played with the most advanced content the community
//! publishes for them on Modrinth (and CurseForge with an API key).
//!
//! The kind of content follows the target:
//! * Paper / Purpur / Folia / Spigot servers: **plugins** (BentoBox add-ons
//!   such as AOneBlock go in `plugins/BentoBox/addons/` with BentoBox).
//! * Fabric / Quilt / Forge / NeoForge servers and instances: **mods**
//!   (dependencies resolved like the Mods tab).
//! * Vanilla servers and instances: **data packs** (in the world's
//!   `datapacks/` before it is first made).
//!
//! Only projects with a version that declares the exact Minecraft version
//! and a matching loader are offered. "Most advanced" is ranked by the
//! gameplay a project describes (islands per player, phases or
//! progression, quests or challenges, teams, recent updates), then by
//! downloads and the last update. Every file is downloaded from the official
//! source at setup time, verified (SHA-1 and SHA-512 from Modrinth, the
//! fingerprint from CurseForge), kept in `Cached-Downloads/` and recorded;
//! nothing is ever updated on its own.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use mclaunch_core::{LoaderKind, Progress, ProgressFn};
use mclaunch_safety::SafePath;
use serde::{Deserialize, Serialize};

use crate::content::{self, ContentKind, ContentVersion};
use crate::mods::{self, cf_get, CfData, ModFile, ProjectRef, Source, CF_API};
use crate::{modrinth, url_encode, LoaderError, Loaders, Result};

// ------------------------------------------------------------------ modes

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Special {
    OneBlock,
    Skyblock,
    AcidIsland,
    LuckyBlock,
    Bingo,
    Uhc,
    Parkour,
    SkyWars,
    BedWars,
    CavesOnly,
    OceanOnly,
}

impl Special {
    pub const ALL: [Special; 11] = [
        Special::OneBlock,
        Special::Skyblock,
        Special::AcidIsland,
        Special::LuckyBlock,
        Special::Bingo,
        Special::Uhc,
        Special::Parkour,
        Special::SkyWars,
        Special::BedWars,
        Special::CavesOnly,
        Special::OceanOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Special::OneBlock => "OneBlock",
            Special::Skyblock => "Skyblock",
            Special::AcidIsland => "AcidIsland",
            Special::LuckyBlock => "Lucky Block",
            Special::Bingo => "Bingo",
            Special::Uhc => "UHC",
            Special::Parkour => "Parkour",
            Special::SkyWars => "SkyWars",
            Special::BedWars => "BedWars",
            Special::CavesOnly => "Caves only",
            Special::OceanOnly => "Ocean only",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Special::OneBlock => "🔳",
            Special::Skyblock => "☁",
            Special::AcidIsland => "🌊",
            Special::LuckyBlock => "🎁",
            Special::Bingo => "🎯",
            Special::Uhc => "❤",
            Special::Parkour => "🏃",
            Special::SkyWars => "⚔",
            Special::BedWars => "🛏",
            Special::CavesOnly => "⛏",
            Special::OceanOnly => "🐟",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Special::OneBlock => "One block that keeps growing back as something new, through phases.",
            Special::Skyblock => "Start on a tiny island in the sky and build everything from it.",
            Special::AcidIsland => "Skyblock on an island in an ocean of acid.",
            Special::LuckyBlock => "Lucky blocks that drop anything from treasure to trouble.",
            Special::Bingo => "Race to collect the items on a bingo card.",
            Special::Uhc => "Ultra Hardcore: no natural healing, last player standing.",
            Special::Parkour => "Jump-and-run courses with checkpoints.",
            Special::SkyWars => "Fight on floating islands until one player or team is left.",
            Special::BedWars => "Protect your bed and destroy the others' (teams).",
            Special::CavesOnly => "A world that is all caves: survive underground.",
            Special::OceanOnly => "A world that is all ocean.",
        }
    }

    /// Searched for.
    fn queries(self) -> &'static [&'static str] {
        match self {
            Special::OneBlock => &["oneblock", "one block"],
            Special::Skyblock => &["skyblock"],
            Special::AcidIsland => &["acidisland", "acid island"],
            Special::LuckyBlock => &["lucky block", "luckyblock"],
            Special::Bingo => &["bingo"],
            Special::Uhc => &["uhc", "ultra hardcore"],
            Special::Parkour => &["parkour"],
            Special::SkyWars => &["skywars"],
            Special::BedWars => &["bedwars", "bed wars"],
            Special::CavesOnly => &["caveblock", "cave world", "caves only"],
            Special::OceanOnly => &["ocean world", "poseidon", "ocean only", "waterworld"],
        }
    }

    /// One of these (lowercase, without spaces, `-` or `_`) must be in the
    /// project's name, short description or address for it to count.
    fn terms(self) -> &'static [&'static str] {
        match self {
            Special::OneBlock => &["oneblock"],
            Special::Skyblock => &["skyblock"],
            Special::AcidIsland => &["acidisland"],
            Special::LuckyBlock => &["luckyblock"],
            Special::Bingo => &["bingo"],
            Special::Uhc => &["uhc", "ultrahardcore"],
            Special::Parkour => &["parkour"],
            Special::SkyWars => &["skywars"],
            Special::BedWars => &["bedwars"],
            Special::CavesOnly => &["caveblock", "caveworld", "cavesonly", "caveonly", "undergroundworld"],
            Special::OceanOnly => &["oceanworld", "poseidon", "oceanonly", "waterworld", "oceanblock"],
        }
    }

    /// Multiplayer arena games: only for servers.
    pub fn servers_only(self) -> bool {
        matches!(self, Special::SkyWars | Special::BedWars)
    }
}

// ----------------------------------------------------------------- target

/// What the mode is set up for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A Bukkit-family server: Modrinth loader names it runs plugins for.
    Plugin { loaders: Vec<String> },
    /// A modded server or instance.
    Mod { loader: LoaderKind },
    /// Vanilla.
    DataPack,
}

impl Target {
    /// For a server of this kind (`paper`, `fabric`, `vanilla`, …).
    pub fn for_server(kind: &str) -> Option<Self> {
        let k = kind.to_ascii_lowercase();
        Some(match k.as_str() {
            "paper" | "purpur" | "folia" | "spigot" => Target::Plugin { loaders: content::plugin_loaders(&k) },
            "fabric" => Target::Mod { loader: LoaderKind::Fabric },
            "forge" => Target::Mod { loader: LoaderKind::Forge },
            "neoforge" => Target::Mod { loader: LoaderKind::NeoForge },
            "vanilla" => Target::DataPack,
            _ => return None,
        })
    }

    /// For an instance with this loader (vanilla: data packs).
    pub fn for_instance(loader: LoaderKind) -> Option<Self> {
        Some(match loader {
            LoaderKind::Vanilla => Target::DataPack,
            LoaderKind::Fabric | LoaderKind::Quilt | LoaderKind::Forge | LoaderKind::NeoForge => Target::Mod { loader },
            _ => return None,
        })
    }

    /// "plugin", "mod", "data pack".
    pub fn noun(&self) -> &'static str {
        match self {
            Target::Plugin { .. } => "plugin",
            Target::Mod { .. } => "mod",
            Target::DataPack => "data pack",
        }
    }

    fn modrinth_type(&self) -> &'static str {
        match self {
            Target::Plugin { .. } => "plugin",
            Target::Mod { .. } => "mod",
            Target::DataPack => "datapack",
        }
    }

    /// Modrinth loader names a version must declare one of.
    pub fn loader_names(&self) -> Vec<String> {
        match self {
            Target::Plugin { loaders } => loaders.clone(),
            Target::Mod { loader } => match loader {
                LoaderKind::Fabric => vec!["fabric".into()],
                LoaderKind::Quilt => vec!["quilt".into(), "fabric".into()],
                LoaderKind::Forge => vec!["forge".into()],
                LoaderKind::NeoForge => vec!["neoforge".into()],
                _ => Vec::new(),
            },
            Target::DataPack => vec!["datapack".into()],
        }
    }

    fn curseforge_class(&self) -> u32 {
        match self {
            Target::Plugin { .. } => 5,
            Target::Mod { .. } => 6,
            Target::DataPack => 6945,
        }
    }

    fn curseforge_loader(&self) -> Option<u32> {
        match self {
            Target::Mod { loader: LoaderKind::Forge } => Some(1),
            Target::Mod { loader: LoaderKind::Fabric } => Some(4),
            Target::Mod { loader: LoaderKind::Quilt } => Some(5),
            Target::Mod { loader: LoaderKind::NeoForge } => Some(6),
            _ => None,
        }
    }
}

// --------------------------------------------------------------- features

/// Gameplay a project describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Feature {
    PerPlayer,
    Progression,
    Quests,
    Teams,
    Maintained,
}

impl Feature {
    pub fn label(self) -> &'static str {
        match self {
            Feature::PerPlayer => "islands or worlds per player",
            Feature::Progression => "phases or progression",
            Feature::Quests => "quests or challenges",
            Feature::Teams => "teams",
            Feature::Maintained => "updated in the last 6 months",
        }
    }

    fn weight(self) -> u32 {
        match self {
            Feature::PerPlayer => 4,
            Feature::Progression | Feature::Quests => 3,
            Feature::Teams | Feature::Maintained => 2,
        }
    }

    fn words(self) -> &'static [&'static str] {
        match self {
            Feature::PerPlayer => &[
                "per player", "per-player", "each player", "every player", "own island", "their own", "your own island",
                "private island", "player island", "personal island", "multiple islands", "island per", "islands for",
                "own oneblock", "own one block", "own world", "per-island",
            ],
            Feature::Progression => &[
                "phase", "stage", "progression", "progress through", "levels", "level up", "tiers", "unlock", "upgrade",
            ],
            Feature::Quests => &["quest", "challenge", "achievement", "advancement", "mission", "goals", "tasks"],
            Feature::Teams => &["team", "co-op", "coop", "cooperative", "party", "invite", "members"],
            Feature::Maintained => &[],
        }
    }
}

/// Days from the date in an RFC 3339 time to `today` (`YYYY-MM-DD`), or
/// `None` if either can't be read.
fn days_between(date: &str, today: &str) -> Option<i64> {
    let day = |s: &str| -> Option<i64> {
        let d = s.get(..10)?;
        let mut p = d.split('-');
        let (y, m, dd): (i64, i64, i64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
        // days from civil (Howard Hinnant)
        let y = if m <= 2 { y - 1 } else { y };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = (m + 9) % 12;
        let doy = (153 * mp + 2) / 5 + dd - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Some(era * 146_097 + doe)
    };
    Some(day(today)? - day(date)?)
}

/// What gameplay `text` (name, descriptions) describes, plus "maintained"
/// when `updated` is within 180 days of `today`.
pub fn detect_features(text: &str, updated: &str, today: &str) -> Vec<Feature> {
    let lower = text.to_lowercase();
    let mut out: Vec<Feature> = [Feature::PerPlayer, Feature::Progression, Feature::Quests, Feature::Teams]
        .into_iter()
        .filter(|f| f.words().iter().any(|w| lower.contains(w)))
        .collect();
    if days_between(updated, today).is_some_and(|d| d <= 180) {
        out.push(Feature::Maintained);
    }
    out
}

pub fn score(features: &[Feature]) -> u32 {
    features.iter().map(|f| f.weight()).sum()
}

// ------------------------------------------------------------ candidates

/// A project that fits the target, with the version that would be used.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub source: Source,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub author: String,
    pub description: String,
    pub downloads: u64,
    /// Last update (RFC 3339).
    pub updated: String,
    pub page: String,
    pub features: Vec<Feature>,
    /// Does the client (players) need it too? (`required`, `optional`,
    /// `unsupported`, or empty when not known.)
    pub client_side: String,
    /// The version that declares this Minecraft version and loader.
    pub version: Option<ContentVersion>,
}

impl Candidate {
    pub fn score(&self) -> u32 {
        score(&self.features)
    }

    /// "OneBlock Plus by Alex · 1.2M downloads · updated 2026-11-03".
    pub fn why(&self) -> String {
        let feats: Vec<&str> = self.features.iter().map(|f| f.label()).collect();
        if feats.is_empty() {
            "the most downloaded compatible one".into()
        } else {
            feats.join(", ")
        }
    }

    pub fn project(&self) -> ProjectRef {
        ProjectRef { source: self.source, id: self.id.clone(), title: self.title.clone() }
    }
}

/// Rank: gameplay first, then downloads, then the last update.
pub fn rank(list: &mut [Candidate]) {
    list.sort_by(|a, b| {
        b.score()
            .cmp(&a.score())
            .then(b.downloads.cmp(&a.downloads))
            .then(b.updated.cmp(&a.updated))
    });
}

fn squash(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| !matches!(c, ' ' | '-' | '_' | '.')).collect()
}

/// Words in the names of helpers for a mode (not the mode itself).
const HELPERS: &[&str] = &["advancement", "recipe", "drops", "addon", "add-on", "tweak", "helper", "utilit", "compat", "integration", "texture", "resource pack", "map art"];

/// Frameworks that are installed as dependencies, never picked themselves.
const FRAMEWORKS: &[&str] = &["bentobox"];

/// Is a search hit really this mode, and usable on the target?
pub fn relevant(mode: Special, title: &str, slug: &str, description: &str, server_side: &str) -> bool {
    // the mode in its name or address, not only mentioned in passing
    // ("great for Skyblock servers")
    let name = squash(&format!("{title} {slug}"));
    if !mode.terms().iter().any(|t| name.contains(t)) {
        return false;
    }
    // add-ons and helpers for a mode aren't the mode
    let t = title.to_lowercase();
    if HELPERS.iter().any(|h| t.contains(h)) {
        return false;
    }
    let lower = format!("{title} {description}").to_lowercase();
    // Hypixel SkyBlock helpers and client-only tools aren't game modes
    if lower.contains("hypixel") || server_side == "unsupported" {
        return false;
    }
    if FRAMEWORKS.contains(&slug.to_lowercase().as_str()) {
        return false;
    }
    // a OneBlock project isn't a Skyblock pick
    if mode == Special::Skyblock && squash(title).contains("oneblock") {
        return false;
    }
    true
}

/// Does a published version declare exactly this Minecraft version and one
/// of the target's loaders?
pub fn fits_exactly(game_versions: &[String], loaders: &[String], mc: &str, want: &[String]) -> bool {
    game_versions.iter().any(|g| g == mc)
        && (want.is_empty() || loaders.iter().any(|l| want.iter().any(|w| w.eq_ignore_ascii_case(l))))
}

// ----------------------------------------------------------------- search

#[derive(Debug, Deserialize)]
struct MrSearch {
    hits: Vec<MrHit>,
}

#[derive(Debug, Deserialize, Clone)]
struct MrHit {
    project_id: String,
    #[serde(default)]
    slug: String,
    title: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    date_modified: String,
    #[serde(default)]
    client_side: String,
    #[serde(default)]
    server_side: String,
}

#[derive(Debug, Deserialize)]
struct MrFull {
    id: String,
    #[serde(default)]
    body: String,
}

/// Results for a mode.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    /// Ranked, best first. Each has a version that fits.
    pub candidates: Vec<Candidate>,
    /// Sources that couldn't be searched (shown, not fatal).
    pub notes: Vec<String>,
}

/// Why nothing can be offered: offline, or no compatible project.
pub fn nothing_found(mode: Special, target: &Target, mc: &str, offline: bool) -> String {
    if offline {
        format!(
            "{} needs the internet: its {} comes from Modrinth or CurseForge. You're offline, so nothing was set up.",
            mode.label(),
            target.noun()
        )
    } else {
        format!(
            "No {} for {} declares support for Minecraft {mc}{}. Pick another Minecraft version{}, or another mode.",
            target.noun(),
            mode.label(),
            match target {
                Target::Plugin { loaders } => format!(" on {}", loaders.first().map(String::as_str).unwrap_or("this server")),
                Target::Mod { loader } => format!(" with {}", loader.label()),
                Target::DataPack => String::new(),
            },
            match target {
                Target::DataPack => " or a mod loader",
                _ => " or server software",
            }
        )
    }
}

fn today() -> String {
    chrono_like_today()
}

/// Today's date without pulling a date crate into this crate.
fn chrono_like_today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Search the mode's content for the target: Modrinth, and CurseForge with
/// a key. `query` searches by name instead of the mode's own words (results
/// still have to fit the version and loader). Fails offline.
pub async fn find(
    l: &Loaders,
    curseforge_key: Option<&str>,
    mode: Special,
    target: &Target,
    mc: &str,
    query: Option<&str>,
) -> Result<Found> {
    if l.http().is_offline() {
        return Err(LoaderError::Failed(nothing_found(mode, target, mc, true)));
    }
    let today = today();
    let mut found = Found::default();
    let loaders = target.loader_names();

    // Modrinth: search, keep what is really this mode, read the full
    // descriptions, rank, then check versions in that order.
    let queries: Vec<String> = match query {
        Some(q) if !q.trim().is_empty() => vec![q.trim().to_string()],
        _ => mode.queries().iter().map(|s| s.to_string()).collect(),
    };
    let mut hits: Vec<MrHit> = Vec::new();
    let mut seen = HashSet::new();
    for q in &queries {
        let mut facets = vec![vec![format!("project_type:{}", target.modrinth_type())], vec![format!("versions:{mc}")]];
        if !matches!(target, Target::DataPack) {
            facets.push(loaders.iter().map(|n| format!("categories:{n}")).collect());
        }
        let facets = serde_json::to_string(&facets).unwrap_or_default();
        let url = format!(
            "{}/search?query={}&limit=30&index=relevance&facets={}",
            modrinth::API,
            url_encode(q),
            url_encode(&facets)
        );
        match l.http().get_json::<MrSearch>(&url).await {
            Ok(res) => {
                for h in res.hits {
                    let by_name = query.is_some_and(|q| !q.trim().is_empty());
                    let ok = if by_name {
                        h.server_side != "unsupported" && !FRAMEWORKS.contains(&h.slug.to_lowercase().as_str())
                    } else {
                        relevant(mode, &h.title, &h.slug, &h.description, &h.server_side)
                    };
                    if ok && seen.insert(h.project_id.clone()) {
                        hits.push(h);
                    }
                }
            }
            Err(e) => found.notes.push(format!("Modrinth: {e}")),
        }
    }
    // full descriptions (one request)
    hits.sort_by_key(|h| std::cmp::Reverse(h.downloads));
    hits.truncate(16);
    let mut bodies: std::collections::HashMap<String, String> = Default::default();
    if !hits.is_empty() {
        let ids: Vec<&str> = hits.iter().map(|h| h.project_id.as_str()).collect();
        let url = format!("{}/projects?ids={}", modrinth::API, url_encode(&serde_json::to_string(&ids).unwrap_or_default()));
        if let Ok(full) = l.http().get_json::<Vec<MrFull>>(&url).await {
            bodies = full.into_iter().map(|p| (p.id, p.body)).collect();
        }
    }
    let mut list: Vec<Candidate> = hits
        .into_iter()
        .map(|h| {
            let body = bodies.get(&h.project_id).cloned().unwrap_or_default();
            let text = format!("{} {} {}", h.title, h.description, body);
            let page = format!("https://modrinth.com/{}/{}", target.modrinth_type(), if h.slug.is_empty() { &h.project_id } else { &h.slug });
            Candidate {
                source: Source::Modrinth,
                features: detect_features(&text, &h.date_modified, &today),
                id: h.project_id,
                slug: h.slug,
                title: h.title,
                author: h.author,
                description: h.description,
                downloads: h.downloads,
                updated: h.date_modified,
                page,
                client_side: h.client_side,
                version: None,
            }
        })
        .collect();

    // CurseForge, with a key
    if let Some(key) = curseforge_key.filter(|k| !k.trim().is_empty()) {
        match curseforge(l, key, mode, target, mc, query, &today).await {
            Ok(mut c) => list.append(&mut c),
            Err(e) => found.notes.push(format!("CurseForge: {e}")),
        }
    }
    rank(&mut list);

    // keep those with a version for exactly this Minecraft and loader
    for mut c in list {
        if found.candidates.len() >= 8 {
            break;
        }
        match fitting_version(l, curseforge_key, &c, target, mc).await {
            Ok(Some(v)) => {
                c.version = Some(v);
                found.candidates.push(c);
            }
            Ok(None) => {}
            Err(e) => found.notes.push(format!("{}: {e}", c.title)),
        }
    }
    Ok(found)
}

async fn curseforge(
    l: &Loaders,
    key: &str,
    mode: Special,
    target: &Target,
    mc: &str,
    query: Option<&str>,
    today: &str,
) -> Result<Vec<Candidate>> {
    let q = query.filter(|q| !q.trim().is_empty()).unwrap_or(mode.queries()[0]);
    let mut url = format!(
        "{CF_API}/mods/search?gameId=432&classId={}&gameVersion={}&searchFilter={}&sortField=2&sortOrder=desc&pageSize=20",
        target.curseforge_class(),
        url_encode(mc),
        url_encode(q)
    );
    if let Some(t) = target.curseforge_loader() {
        url.push_str(&format!("&modLoaderType={t}"));
    }
    let res: CfData<Vec<serde_json::Value>> = cf_get(l, key, &url).await?;
    let mut out = Vec::new();
    for m in res.data {
        let id = m["id"].as_u64().unwrap_or(0);
        let title = m["name"].as_str().unwrap_or_default().to_string();
        let slug = m["slug"].as_str().unwrap_or_default().to_string();
        let summary = m["summary"].as_str().unwrap_or_default().to_string();
        if id == 0 || (query.is_none() && !relevant(mode, &title, &slug, &summary, "")) {
            continue;
        }
        let updated = m["dateModified"].as_str().unwrap_or_default().to_string();
        let desc: String = cf_get::<CfData<String>>(l, key, &format!("{CF_API}/mods/{id}/description"))
            .await
            .map(|d| d.data)
            .unwrap_or_default();
        out.push(Candidate {
            source: Source::CurseForge,
            features: detect_features(&format!("{title} {summary} {desc}"), &updated, today),
            id: id.to_string(),
            slug,
            author: m["authors"][0]["name"].as_str().unwrap_or_default().to_string(),
            description: summary,
            downloads: m["downloadCount"].as_f64().unwrap_or(0.0) as u64,
            updated,
            page: m["links"]["websiteUrl"].as_str().unwrap_or_default().to_string(),
            client_side: String::new(),
            version: None,
            title,
        });
    }
    Ok(out)
}

/// The newest version (releases first) of a candidate that declares this
/// exact Minecraft version and a target loader.
async fn fitting_version(l: &Loaders, key: Option<&str>, c: &Candidate, target: &Target, mc: &str) -> Result<Option<ContentVersion>> {
    let want = target.loader_names();
    let versions: Vec<ContentVersion> = match (c.source, target) {
        (Source::Modrinth, _) => modrinth_versions(l, &c.id, &c.title, target).await?,
        (Source::CurseForge, Target::Mod { .. }) => mods::list_versions(l, key, &c.project())
            .await?
            .into_iter()
            .map(|v| ContentVersion {
                loaders: v.loaders.iter().map(|k| k.label().to_ascii_lowercase()).collect(),
                file: v.file,
                game_versions: v.game_versions,
                release: v.release,
            })
            .collect(),
        (Source::CurseForge, _) => {
            let kind = if matches!(target, Target::DataPack) { ContentKind::DataPack } else { ContentKind::Plugin };
            content::list_versions(l, key, kind, &c.project()).await?
        }
        (Source::Local, _) => Vec::new(),
    };
    // CurseForge doesn't tag plugins and data packs by loader
    let loaders_known = |v: &ContentVersion| !v.loaders.is_empty();
    let fit = |v: &&ContentVersion| {
        if loaders_known(v) {
            fits_exactly(&v.game_versions, &v.loaders, mc, &want)
        } else {
            fits_exactly(&v.game_versions, &[], mc, &[])
        }
    };
    let best = versions.iter().filter(fit).find(|v| v.release).or_else(|| versions.iter().find(fit));
    Ok(best.cloned())
}

/// Every version of a Modrinth project, with its files' SHA-512 kept for
/// checking.
async fn modrinth_versions(l: &Loaders, id: &str, title: &str, target: &Target) -> Result<Vec<ContentVersion>> {
    let url = format!("{}/project/{}/version", modrinth::API, id);
    let cache = l.cache_dir("modrinth").join(format!("all-versions-{}.json", url_encode(id)));
    let (versions, _): (Vec<modrinth::MrVersion>, bool) = l.cached_json(&url, &cache).await?;
    Ok(versions
        .into_iter()
        .filter_map(|v| {
            let file = v.primary_file()?.clone();
            if !mclaunch_safety::is_plain_name(&file.filename) {
                return None;
            }
            Some(ContentVersion {
                release: v.version_type == "release",
                game_versions: v.game_versions.clone(),
                loaders: v.loaders.iter().map(|s| s.to_ascii_lowercase()).collect(),
                file: ModFile {
                    project: ProjectRef { source: Source::Modrinth, id: v.project_id.clone(), title: title.to_string() },
                    version_id: v.id.clone(),
                    version: v.version_number.clone(),
                    file_name: file.filename.clone(),
                    urls: vec![file.url.clone()],
                    sha1: file.hashes.sha1.clone(),
                    size: file.size,
                    deps: Vec::new(),
                    page: format!("https://modrinth.com/{}/{}", target.modrinth_type(), v.project_id),
                },
            })
        })
        .collect())
}

/// Which modes have something for the target (a quick search each, for the
/// mode picker): `(mode, Ok(how many) | Err(why not))`.
pub async fn availability(l: &Loaders, mode: Special, target: &Target, mc: &str) -> std::result::Result<usize, String> {
    if l.http().is_offline() {
        return Err("You're offline".into());
    }
    let mut n = 0;
    for q in mode.queries() {
        let mut facets = vec![vec![format!("project_type:{}", target.modrinth_type())], vec![format!("versions:{mc}")]];
        if !matches!(target, Target::DataPack) {
            facets.push(target.loader_names().iter().map(|x| format!("categories:{x}")).collect());
        }
        let url = format!(
            "{}/search?query={}&limit=20&facets={}",
            modrinth::API,
            url_encode(q),
            url_encode(&serde_json::to_string(&facets).unwrap_or_default())
        );
        let res: MrSearch = l.http().get_json(&url).await.map_err(|e| e.to_string())?;
        n += res.hits.iter().filter(|h| relevant(mode, &h.title, &h.slug, &h.description, &h.server_side)).count();
    }
    if n == 0 {
        Err(format!("Nothing for Minecraft {mc} as a {}", target.noun()))
    } else {
        Ok(n)
    }
}

// ---------------------------------------------------------------- staging

/// Where a staged file goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dest {
    /// Relative to the server or instance folder (`plugins/x.jar`,
    /// `mods/x.jar`).
    Root(String),
    /// Inside the world folder (`datapacks/x.zip`).
    World(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedFile {
    /// The verified file in `Cached-Downloads/` (or the staging folder).
    pub src: PathBuf,
    pub dest: Dest,
    pub title: String,
    pub version: String,
    pub source: Source,
    pub project_id: String,
    pub version_id: String,
    pub sha1: Option<String>,
    /// Installed because something else needs it.
    pub dependency: bool,
}

/// Everything a mode needs, downloaded and checked, not yet installed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Staged {
    pub mode: Option<Special>,
    pub files: Vec<StagedFile>,
    pub notes: Vec<String>,
    /// Mods players need too (the server's mod is required on clients).
    pub client_mods: Vec<ProjectRef>,
    /// Mod records from the Mods tab's installer (written with `mods/`).
    pub mod_records: Vec<mods::ModRecord>,
}

/// The record of what a mode installed, in the server or instance folder.
pub const RECORD_FILE: &str = "mclaunch-community.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    installed: Vec<RecordEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RecordEntry {
    mode: String,
    file: String,
    title: String,
    version: String,
    source: Source,
    project_id: String,
    version_id: String,
    sha1: Option<String>,
    dependency: bool,
}

/// Download and check everything the candidate needs into the cache (and,
/// for mods, a staging folder), without touching the target. Fails, naming
/// what is missing, if a required dependency can't be found.
#[allow(clippy::too_many_arguments)]
pub async fn stage(
    l: &Loaders,
    curseforge_key: Option<&str>,
    mode: Special,
    c: &Candidate,
    target: &Target,
    mc: &str,
    staging: &Path,
    progress: &ProgressFn,
) -> Result<Staged> {
    let mut staged = Staged { mode: Some(mode), ..Default::default() };
    let version = c
        .version
        .clone()
        .ok_or_else(|| LoaderError::Failed(format!("{} has no version for Minecraft {mc}", c.title)))?;
    match target {
        Target::Mod { loader } => {
            // the Mods tab's installer, into a staging folder
            let t = mods::Target { dir: staging.to_path_buf(), loader: *loader, mc: mc.to_string() };
            l.safe().create_dir_all(&t.mods_dir())?;
            let mv = mods::ModVersion {
                file: version.file.clone(),
                game_versions: version.game_versions.clone(),
                loaders: vec![*loader],
                release: version.release,
            };
            let report = mods::install_version(l, curseforge_key, &mv, &t, progress).await?;
            staged.notes.extend(report.notes);
            // what the jars themselves require but Modrinth doesn't list
            // (e.g. Fabric API), the way the Mods tab's checker finds it
            for _ in 0..3 {
                let installed = mods::list_installed(staging);
                let missing: Vec<crate::modcheck::Issue> = crate::modcheck::check(&installed, *loader, mc)
                    .into_iter()
                    .filter(|i| i.kind == crate::modcheck::IssueKind::MissingDependency)
                    .collect();
                if missing.is_empty() {
                    break;
                }
                for issue in &missing {
                    let slug = issue.fixes.iter().find_map(|(_, f)| match f {
                        crate::modcheck::Fix::Install(slug) => Some(slug.clone()),
                        _ => None,
                    });
                    let Some(slug) = slug else {
                        return Err(LoaderError::Failed(format!("{}: {}. Nothing was set up.", issue.title, issue.detail)));
                    };
                    let title = modrinth::project(l, &slug).await.map(|p| p.title).unwrap_or_else(|_| slug.clone());
                    let p = ProjectRef { source: Source::Modrinth, id: slug.clone(), title };
                    mods::install(l, curseforge_key, &p, &t, progress).await.map_err(|e| {
                        LoaderError::Failed(format!("{} needs {slug}, which couldn't be installed: {e}. Nothing was set up.", c.title))
                    })?;
                }
            }
            if let Some(i) = crate::modcheck::check(&mods::list_installed(staging), *loader, mc)
                .into_iter()
                .find(|i| i.kind == crate::modcheck::IssueKind::MissingDependency)
            {
                return Err(LoaderError::Failed(format!("{}: {}. Nothing was set up.", i.title, i.detail)));
            }
            staged.mod_records = mods::load_index(staging);
            for e in std::fs::read_dir(t.mods_dir()).map_err(crate::io_err(&t.mods_dir()))?.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let rec = staged.mod_records.iter().find(|r| r.file == name);
                staged.files.push(StagedFile {
                    src: e.path(),
                    dest: Dest::Root(format!("mods/{name}")),
                    title: rec.map(|r| r.title.clone()).unwrap_or_else(|| name.clone()),
                    version: rec.map(|r| r.version.clone()).unwrap_or_default(),
                    source: rec.map(|r| r.source).unwrap_or_default(),
                    project_id: rec.map(|r| r.project_id.clone()).unwrap_or_default(),
                    version_id: rec.map(|r| r.version_id.clone()).unwrap_or_default(),
                    sha1: mclaunch_download::hash::sha1_file(&e.path()).ok(),
                    dependency: rec.is_some_and(|r| r.dependency),
                });
            }
            // players need the mod (and what it needs) too
            if c.client_side == "required" {
                staged.client_mods = staged
                    .mod_records
                    .iter()
                    .filter(|r| r.source == Source::Modrinth && !r.project_id.is_empty())
                    .map(|r| ProjectRef { source: r.source, id: r.project_id.clone(), title: r.title.clone() })
                    .collect();
                if staged.client_mods.is_empty() {
                    staged.client_mods.push(c.project());
                }
            }
        }
        Target::Plugin { .. } | Target::DataPack => {
            let kind = if matches!(target, Target::DataPack) { ContentKind::DataPack } else { ContentKind::Plugin };
            let mut queue: Vec<(ContentVersion, bool)> = vec![(version, false)];
            let mut done: BTreeSet<String> = BTreeSet::new();
            while let Some((v, dependency)) = queue.pop() {
                if !done.insert(v.file.project.id.clone()) || done.len() > 12 {
                    continue;
                }
                let filter = content::ContentFilter { mc: Some(mc.to_string()), loaders: target.loader_names() };
                progress(Progress::stage(format!("Downloading {}", v.file.file_name)));
                let path = content::download(l, kind, &v, &filter, progress).await?;
                verify_extra(l, curseforge_key, &v, &path).await?;
                let mut dest_dir = if kind == ContentKind::DataPack { "datapacks".to_string() } else { "plugins".to_string() };
                if kind == ContentKind::Plugin {
                    // what the jar itself says it needs
                    let info = plugin_info(&path);
                    if info.bentobox_addon {
                        dest_dir = "plugins/BentoBox/addons".into();
                        queue.push((require(l, "bentobox", "BentoBox", target, mc, &v.file.project.title).await?, true));
                    }
                    for name in info.depend {
                        if done.iter().any(|d| d.eq_ignore_ascii_case(&name)) || name.eq_ignore_ascii_case("bentobox") && info.bentobox_addon {
                            continue;
                        }
                        let dep = by_name(l, &name, target, mc).await?.ok_or_else(|| {
                            LoaderError::Failed(format!(
                                "{} needs the plugin \"{name}\", which isn't on Modrinth for Minecraft {mc}. Nothing was set up.",
                                v.file.project.title
                            ))
                        })?;
                        queue.push((dep, true));
                    }
                }
                // what Modrinth says it needs
                if v.file.project.source == Source::Modrinth {
                    if let Ok(full) = modrinth::version(l, &v.file.version_id).await {
                        for d in full.dependencies.iter().filter(|d| d.dependency_type == "required") {
                            let Some(pid) = &d.project_id else { continue };
                            if done.contains(pid) {
                                continue;
                            }
                            let title = modrinth::project(l, pid).await.map(|p| p.title).unwrap_or_else(|_| pid.clone());
                            queue.push((require(l, pid, &title, target, mc, &v.file.project.title).await?, true));
                        }
                    }
                }
                staged.files.push(StagedFile {
                    src: path,
                    dest: if kind == ContentKind::DataPack {
                        Dest::World(format!("{dest_dir}/{}", v.file.file_name))
                    } else {
                        Dest::Root(format!("{dest_dir}/{}", v.file.file_name))
                    },
                    title: v.file.project.title.clone(),
                    version: v.file.version.clone(),
                    source: v.file.project.source,
                    project_id: v.file.project.id.clone(),
                    version_id: v.file.version_id.clone(),
                    sha1: v.file.sha1.clone(),
                    dependency,
                });
            }
        }
    }
    Ok(staged)
}

/// A required Modrinth project's version for the target, or an error
/// naming it.
async fn require(l: &Loaders, id: &str, title: &str, target: &Target, mc: &str, needed_by: &str) -> Result<ContentVersion> {
    let versions = modrinth_versions(l, id, title, target).await?;
    let want = target.loader_names();
    let fit = |v: &&ContentVersion| fits_exactly(&v.game_versions, &v.loaders, mc, &want);
    versions
        .iter()
        .filter(fit)
        .find(|v| v.release)
        .or_else(|| versions.iter().find(fit))
        .cloned()
        .ok_or_else(|| {
            LoaderError::Failed(format!(
                "{needed_by} needs {title}, which has no version for Minecraft {mc} here. Nothing was set up."
            ))
        })
}

/// A plugin by the name in another plugin's `depend:` list.
async fn by_name(l: &Loaders, name: &str, target: &Target, mc: &str) -> Result<Option<ContentVersion>> {
    let facets = serde_json::to_string(&vec![
        vec!["project_type:plugin".to_string()],
        vec![format!("versions:{mc}")],
        target.loader_names().iter().map(|n| format!("categories:{n}")).collect(),
    ])
    .unwrap_or_default();
    let url = format!("{}/search?query={}&limit=10&facets={}", modrinth::API, url_encode(name), url_encode(&facets));
    let res: MrSearch = l.http().get_json(&url).await?;
    let want = squash(name);
    let Some(hit) = res.hits.into_iter().find(|h| squash(&h.title) == want || squash(&h.slug) == want) else {
        return Ok(None);
    };
    Ok(require(l, &hit.project_id, &hit.title, target, mc, name).await.ok())
}

/// What a plugin jar declares.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PluginInfo {
    /// Hard dependencies (`depend:`).
    pub depend: Vec<String>,
    /// A BentoBox add-on (`addon.yml`): goes in `plugins/BentoBox/addons/`
    /// and needs BentoBox.
    pub bentobox_addon: bool,
}

pub fn plugin_info(jar: &Path) -> PluginInfo {
    let read = |name: &str| crate::read_zip_entry(jar, name).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned());
    let mut info = PluginInfo { bentobox_addon: read("addon.yml").is_some(), ..Default::default() };
    if let Some(yml) = read("plugin.yml").or_else(|| read("paper-plugin.yml")) {
        info.depend = yaml_list(&yml, "depend");
    }
    info
}

/// A top-level YAML list (`key: [a, b]` or `key:\n  - a\n  - b`).
pub fn yaml_list(yml: &str, key: &str) -> Vec<String> {
    let mut lines = yml.lines().peekable();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix(key).and_then(|r| r.trim_start().strip_prefix(':')) else { continue };
        let rest = rest.trim();
        let clean = |s: &str| s.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            return inner.split(',').map(clean).filter(|s| !s.is_empty()).collect();
        }
        if !rest.is_empty() {
            return vec![clean(rest)];
        }
        let mut out = Vec::new();
        while let Some(next) = lines.peek() {
            let t = next.trim_start();
            if let Some(item) = t.strip_prefix("- ") {
                out.push(clean(item));
                lines.next();
            } else if t.is_empty() || t.starts_with('#') {
                lines.next();
            } else {
                break;
            }
        }
        return out;
    }
    Vec::new()
}

/// Check what the download's SHA-1 doesn't cover: Modrinth's SHA-512,
/// CurseForge's fingerprint.
async fn verify_extra(l: &Loaders, key: Option<&str>, v: &ContentVersion, path: &Path) -> Result<()> {
    match v.file.project.source {
        Source::Modrinth => {
            let full = modrinth::version(l, &v.file.version_id).await?;
            let want = full.files.iter().find(|f| f.filename == v.file.file_name).and_then(|f| f.hashes.sha512.clone());
            if let Some(want) = want {
                let got = mclaunch_download::hash::sha512_file(path).map_err(crate::io_err(path))?;
                if !got.eq_ignore_ascii_case(&want) {
                    let _ = l.safe().remove_file(path);
                    return Err(LoaderError::Failed(format!("{} failed its SHA-512 check", v.file.file_name)));
                }
            }
        }
        Source::CurseForge => {
            if let Some(k) = key.filter(|k| !k.trim().is_empty()) {
                let url = format!("{CF_API}/mods/{}/files/{}", v.file.project.id, v.file.version_id);
                if let Ok(d) = cf_get::<CfData<serde_json::Value>>(l, k, &url).await {
                    if let Some(want) = d.data["fileFingerprint"].as_u64() {
                        let bytes = std::fs::read(path).map_err(crate::io_err(path))?;
                        if crate::mldeps::curseforge_fingerprint(&bytes) as u64 != want {
                            let _ = l.safe().remove_file(path);
                            return Err(LoaderError::Failed(format!("{} failed its CurseForge fingerprint check", v.file.file_name)));
                        }
                    }
                }
            }
        }
        Source::Local => {}
    }
    Ok(())
}

/// Put the staged files into the server or instance folder (`root`), the
/// data packs into `world` (relative to `root`), and record them. Files
/// are only ever added.
pub fn apply(safe: &SafePath, root: &Path, world: &str, staged: &Staged) -> Result<Vec<String>> {
    let mut added = Vec::new();
    for f in &staged.files {
        let dest = match &f.dest {
            Dest::Root(rel) => root.join(rel),
            Dest::World(rel) => root.join(world).join(rel),
        };
        let parent = dest.parent().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf());
        let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let content::Added::Added(_) = content::add_file(safe, &f.src, &parent, &name)? {
            added.push(format!("{} {}", f.title, f.version).trim().to_string());
        }
    }
    // the Mods tab's records, so Check for updates knows these mods
    if !staged.mod_records.is_empty() {
        let mut records = mods::load_index(root);
        for r in &staged.mod_records {
            records.retain(|x| x.file != r.file);
            records.push(r.clone());
        }
        mods::save_index_pub(safe, root, &records)?;
    }
    let path = root.join(RECORD_FILE);
    let mut rec: Record = mclaunch_core::read_json(&path).unwrap_or_default();
    for f in &staged.files {
        let file = match &f.dest {
            Dest::Root(r) => r.clone(),
            Dest::World(r) => format!("{world}/{r}"),
        };
        rec.installed.retain(|e| e.file != file);
        rec.installed.push(RecordEntry {
            mode: staged.mode.map(|m| m.label().to_string()).unwrap_or_default(),
            file,
            title: f.title.clone(),
            version: f.version.clone(),
            source: f.source,
            project_id: f.project_id.clone(),
            version_id: f.version_id.clone(),
            sha1: f.sha1.clone(),
            dependency: f.dependency,
        });
    }
    let json = serde_json::to_vec_pretty(&rec).map_err(|e| LoaderError::Failed(e.to_string()))?;
    safe.write(&path, &json)?;
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(title: &str, features: &[Feature], downloads: u64, updated: &str) -> Candidate {
        Candidate {
            source: Source::Modrinth,
            id: title.to_lowercase(),
            slug: title.to_lowercase(),
            title: title.into(),
            author: "a".into(),
            description: String::new(),
            downloads,
            updated: updated.into(),
            page: String::new(),
            features: features.to_vec(),
            client_side: String::new(),
            version: None,
        }
    }

    #[test]
    fn features_come_first_then_downloads_then_updates() {
        let mut list = vec![
            cand("Popular", &[Feature::Maintained], 5_000_000, "2026-12-01"),
            cand("Complete", &[Feature::PerPlayer, Feature::Progression, Feature::Teams], 10_000, "2026-06-01"),
            cand("Phases", &[Feature::Progression, Feature::Quests], 80_000, "2026-11-01"),
            cand("Phases older", &[Feature::Progression, Feature::Quests], 80_000, "2025-01-01"),
        ];
        rank(&mut list);
        let order: Vec<&str> = list.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(order, ["Complete", "Phases", "Phases older", "Popular"]);
        assert_eq!(list[0].why(), "islands or worlds per player, phases or progression, teams");
    }

    #[test]
    fn reads_gameplay_from_descriptions() {
        let f = detect_features(
            "Every player gets their own island. Progress through 12 phases, complete challenges, invite friends to your team.",
            "2026-11-20T10:00:00Z",
            "2026-12-18",
        );
        assert_eq!(f, vec![Feature::PerPlayer, Feature::Progression, Feature::Quests, Feature::Teams, Feature::Maintained]);
        assert!(detect_features("A oneblock map", "2024-01-01", "2026-12-18").is_empty());
        assert_eq!(days_between("2026-12-01T00:00:00Z", "2026-12-18"), Some(17));
        assert_eq!(days_between("2025-12-18", "2026-12-18"), Some(365));
    }

    #[test]
    fn only_real_game_modes_count() {
        assert!(relevant(Special::OneBlock, "OneBlock Reborn", "oneblock-reborn", "An adventure", "required"));
        assert!(relevant(Special::OneBlock, "Just One Block", "just-one-block", "One Block plugin", "required"));
        assert!(!relevant(Special::Skyblock, "Skyblocker", "skyblocker-liap", "Hypixel Skyblock Mod", "unsupported"));
        assert!(!relevant(Special::Skyblock, "Firmament", "firmament", "A Hypixel SkyBlock QOL mod", "optional"));
        assert!(!relevant(Special::OneBlock, "BentoBox", "bentobox", "SkyBlock, OneBlock, ...", "required"), "framework");
        assert!(!relevant(Special::Skyblock, "OneBlock Plus", "oneblock-plus", "a skyblock challenge", "required"));
        assert!(relevant(Special::Skyblock, "Standard SkyBlock", "standard-skyblock", "Classic SkyBlock", "required"));
        assert!(!relevant(Special::Bingo, "Better Chests", "better-chests", "storage", "required"));
        // only mentioned in the description, or a helper for the mode
        assert!(!relevant(Special::OneBlock, "TimberReplant", "timberreplant", "Great for OneBlock and Skyblock servers", "required"));
        assert!(!relevant(Special::Skyblock, "SkyBlock Advancements", "skyblock-advancements", "guides skyblock", "required"));
        assert!(!relevant(Special::Skyblock, "Caelum Creo: Recipes for skyblock", "caelum-creo", "recipes", "required"));
        assert!(relevant(Special::Uhc, "UHC Core", "uhccore", "Ultra Hardcore games", "required"));
    }

    #[test]
    fn exact_version_and_loader_only() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(fits_exactly(&s(&["1.21.1", "1.21"]), &s(&["paper"]), "1.21.1", &s(&["paper", "spigot"])));
        assert!(!fits_exactly(&s(&["1.21"]), &s(&["paper"]), "1.21.1", &s(&["paper"])), "1.21 isn't 1.21.1");
        assert!(!fits_exactly(&s(&["1.21.1"]), &s(&["fabric"]), "1.21.1", &s(&["forge"])));
        assert!(fits_exactly(&s(&["1.21.1"]), &s(&["datapack", "fabric"]), "1.21.1", &s(&["datapack"])));
        assert!(!fits_exactly(&s(&["1.21.1"]), &s(&["fabric"]), "1.21.1", &s(&["datapack"])), "a mod build isn't a data pack");
    }

    #[test]
    fn content_type_follows_the_target() {
        assert_eq!(Target::for_server("Paper"), Some(Target::Plugin { loaders: vec!["paper".into(), "spigot".into(), "bukkit".into()] }));
        assert_eq!(Target::for_server("folia").unwrap().loader_names(), vec!["folia".to_string()]);
        assert_eq!(Target::for_server("fabric"), Some(Target::Mod { loader: LoaderKind::Fabric }));
        assert_eq!(Target::for_server("vanilla"), Some(Target::DataPack));
        assert_eq!(Target::for_instance(LoaderKind::Vanilla), Some(Target::DataPack));
        assert_eq!(Target::for_instance(LoaderKind::Quilt).unwrap().loader_names(), vec!["quilt".to_string(), "fabric".to_string()]);
        assert_eq!(Target::for_instance(LoaderKind::OptiFine), None);
        assert_eq!(Target::DataPack.noun(), "data pack");
        assert_eq!(Target::for_server("paper").unwrap().noun(), "plugin");
    }

    #[test]
    fn offline_and_no_match_messages() {
        let t = Target::for_server("paper").unwrap();
        let off = nothing_found(Special::OneBlock, &t, "1.21.1", true);
        assert!(off.contains("offline") && off.contains("nothing was set up"), "{off}");
        let none = nothing_found(Special::Bingo, &Target::DataPack, "1.8.9", false);
        assert_eq!(none, "No data pack for Bingo declares support for Minecraft 1.8.9. Pick another Minecraft version or a mod loader, or another mode.");
        let m = nothing_found(Special::Skyblock, &Target::Mod { loader: LoaderKind::Forge }, "1.20.1", false);
        assert!(m.contains("with Forge"), "{m}");
    }

    #[test]
    fn plugin_yml_lists() {
        assert_eq!(yaml_list("name: X\ndepend: [Vault, \"BentoBox\"]\n", "depend"), vec!["Vault", "BentoBox"]);
        assert_eq!(yaml_list("depend:\n  - WorldEdit\n  - Multiverse-Core\nsoftdepend: [x]\n", "depend"), vec!["WorldEdit", "Multiverse-Core"]);
        assert_eq!(yaml_list("depend: Vault\n", "depend"), vec!["Vault"]);
        assert!(yaml_list("softdepend: [a]\n", "depend").is_empty());
    }

    #[test]
    fn bentobox_addons_are_recognised() {
        let d = tempfile::tempdir().unwrap();
        let jar = d.path().join("AOneBlock.jar");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&jar).unwrap());
        for (n, b) in [("plugin.yml", "name: BentoBox-AOneBlock\nmain: x.AOneBlockPladdon\n"), ("addon.yml", "name: AOneBlock\n")] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, b.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let info = plugin_info(&jar);
        assert!(info.bentobox_addon);
        assert!(info.depend.is_empty());
    }

    #[test]
    fn today_is_a_date() {
        let t = today();
        assert_eq!(t.len(), 10);
        assert!(t.starts_with("20"));
    }
}
