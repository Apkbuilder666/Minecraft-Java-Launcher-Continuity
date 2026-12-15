//! Mod conflict and dependency checker: looks at the jars of an instance
//! (only what they declare, nothing is downloaded) and finds what would
//! stop the game or crash it at start:
//!
//! - the same mod twice,
//! - mods made for another loader,
//! - required mods that are missing or disabled,
//! - mods that declare themselves incompatible with each other,
//! - mods made for another Minecraft version.
//!
//! Nothing here changes files: each problem carries suggested fixes that
//! the user can click.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use mclaunch_core::LoaderKind;
use serde::{Deserialize, Serialize};

use crate::modpack::scan;
use crate::mods::InstalledMod;

// ------------------------------------------------------------ versions

/// A version requirement as a mod declares it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VersionReq {
    /// Fabric / Quilt style: `>=1.20 <1.21`, `~1.20.1`, `1.20.x`, `*`,
    /// alternatives separated by `||`.
    Semver(String),
    /// Forge / NeoForge (Maven) style: `[1.20.1]`, `[1.20,1.21)`.
    Maven(String),
}

impl VersionReq {
    pub fn text(&self) -> &str {
        match self {
            VersionReq::Semver(s) | VersionReq::Maven(s) => s,
        }
    }

    /// Does `version` satisfy this? `None` when either side cannot be
    /// understood (then nothing is reported).
    pub fn matches(&self, version: &str) -> Option<bool> {
        let v = parse_num(version)?;
        match self {
            VersionReq::Semver(s) => semver_matches(s, &v),
            VersionReq::Maven(s) => maven_matches(s, &v),
        }
    }

    /// Short human text: `1.20.1`, `1.20 – 1.20.4`, `>=1.21`.
    pub fn display(&self) -> String {
        let t = self.text().trim();
        match self {
            VersionReq::Maven(_) => {
                let inner = t.trim_start_matches(['[', '(']).trim_end_matches([']', ')']);
                match inner.split_once(',') {
                    None => inner.to_string(),
                    Some((lo, hi)) if hi.trim().is_empty() => format!("{} or newer", lo.trim()),
                    Some((lo, hi)) if lo.trim().is_empty() => format!("older than {}", hi.trim()),
                    Some((lo, hi)) => {
                        let hi_word = if t.ends_with(']') { "up to" } else { "before" };
                        format!("{} {hi_word} {}", lo.trim(), hi.trim())
                    }
                }
            }
            VersionReq::Semver(_) => t.replace("||", "or"),
        }
    }
}

/// `1.20.1` → `[1, 20, 1]`; build/pre-release tails (`-beta`, `+mc1.20`)
/// are ignored. `None` when a part is not a number.
fn parse_num(v: &str) -> Option<Vec<u64>> {
    let core = v.trim().split(['-', '+', ' ']).next()?;
    if core.is_empty() {
        return None;
    }
    core.split('.').map(|p| p.parse::<u64>().ok()).collect()
}

fn cmp_num(a: &[u64], b: &[u64]) -> Ordering {
    let n = a.len().max(b.len());
    (0..n)
        .map(|i| a.get(i).copied().unwrap_or(0).cmp(&b.get(i).copied().unwrap_or(0)))
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// `next(v, i)`: v with part `i` increased and the rest dropped.
fn bump(v: &[u64], i: usize) -> Vec<u64> {
    let mut out: Vec<u64> = v.iter().take(i + 1).copied().collect();
    while out.len() <= i {
        out.push(0);
    }
    out[i] += 1;
    out
}

fn semver_matches(pred: &str, v: &[u64]) -> Option<bool> {
    let pred = pred.trim();
    if pred.is_empty() || pred == "*" {
        return Some(true);
    }
    let mut any_known = false;
    for alt in pred.split("||") {
        match semver_all(alt, v) {
            Some(true) => return Some(true),
            Some(false) => any_known = true,
            None => {}
        }
    }
    any_known.then_some(false)
}

fn semver_all(alt: &str, v: &[u64]) -> Option<bool> {
    let mut ok = true;
    for token in alt.split_whitespace() {
        ok &= semver_token(token, v)?;
    }
    Some(ok)
}

fn semver_token(token: &str, v: &[u64]) -> Option<bool> {
    if token == "*" || token.eq_ignore_ascii_case("x") {
        return Some(true);
    }
    let op_len = token
        .find(|c: char| !matches!(c, '<' | '>' | '=' | '~' | '^'))
        .unwrap_or(token.len());
    let (op, ver) = token.split_at(op_len);
    // `1.20.x` / `1.20.*`: the parts before the wildcard.
    let (ver, wildcard) = match ver.find([ 'x', 'X', '*']) {
        Some(i) => (ver[..i].trim_end_matches('.'), true),
        None => (ver, false),
    };
    let want = if ver.is_empty() { Vec::new() } else { parse_num(ver)? };
    if wildcard {
        if want.is_empty() {
            return Some(true);
        }
        let lo = want.clone();
        let hi = bump(&want, want.len() - 1);
        let inside = cmp_num(v, &lo).is_ge() && cmp_num(v, &hi).is_lt();
        return Some(match op {
            "" | "=" => inside,
            ">=" => cmp_num(v, &lo).is_ge(),
            ">" => cmp_num(v, &hi).is_ge(),
            "<" => cmp_num(v, &lo).is_lt(),
            "<=" => cmp_num(v, &hi).is_lt(),
            _ => inside,
        });
    }
    let c = cmp_num(v, &want);
    Some(match op {
        "" | "=" => c.is_eq(),
        ">=" => c.is_ge(),
        ">" => c.is_gt(),
        "<" => c.is_lt(),
        "<=" => c.is_le(),
        // ~1.20.1: >=1.20.1 <1.21; ~1.20: >=1.20 <1.21.
        "~" => c.is_ge() && cmp_num(v, &bump(&want, 1.min(want.len().saturating_sub(1)))).is_lt(),
        // ^1.20.1: >=1.20.1 <2.
        "^" => c.is_ge() && cmp_num(v, &bump(&want, 0)).is_lt(),
        _ => return None,
    })
}

fn maven_matches(spec: &str, v: &[u64]) -> Option<bool> {
    let spec = spec.trim();
    if spec.is_empty() || spec == "*" {
        return Some(true);
    }
    // A bare version is only a recommendation in Maven: anything goes.
    if !spec.starts_with(['[', '(']) {
        return None;
    }
    let mut any = false;
    let mut rest = spec;
    while let Some(start) = rest.find(['[', '(']) {
        let tail = &rest[start..];
        let end = tail.find([']', ')'])?;
        let range = &tail[..=end];
        any = true;
        if maven_range(range, v)? {
            return Some(true);
        }
        rest = &tail[end + 1..];
    }
    any.then_some(false)
}

fn maven_range(range: &str, v: &[u64]) -> Option<bool> {
    let lo_inc = range.starts_with('[');
    let hi_inc = range.ends_with(']');
    let inner = &range[1..range.len() - 1];
    match inner.split_once(',') {
        None => Some(cmp_num(v, &parse_num(inner)?).is_eq()),
        Some((lo, hi)) => {
            let (lo, hi) = (lo.trim(), hi.trim());
            if !lo.is_empty() {
                let c = cmp_num(v, &parse_num(lo)?);
                if c.is_lt() || (c.is_eq() && !lo_inc) {
                    return Some(false);
                }
            }
            if !hi.is_empty() {
                let c = cmp_num(v, &parse_num(hi)?);
                if c.is_gt() || (c.is_eq() && !hi_inc) {
                    return Some(false);
                }
            }
            Some(true)
        }
    }
}

// ------------------------------------------------------------ checking

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// The game will most likely not start, or crash.
    Problem,
    /// Might work, worth a look.
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    Duplicate,
    WrongLoader,
    MissingDependency,
    DisabledDependency,
    Incompatible,
    WrongMinecraft,
    NoMetadata,
}

/// A suggested fix the user can click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    /// Disable this file (rename to `.disabled`).
    Disable(String),
    /// Enable this file.
    Enable(String),
    /// Install this Modrinth project (slug) and its dependencies.
    Install(String),
    /// Search Browse → Mods for this text.
    Search(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    pub kind: IssueKind,
    pub title: String,
    pub detail: String,
    /// `(button label, fix)`.
    pub fixes: Vec<(String, Fix)>,
}

/// Modrinth slug for a mod id, where they differ.
pub fn modrinth_slug(id: &str) -> String {
    match id {
        "fabric" | "fabric-api" => "fabric-api",
        "cloth-config2" | "cloth_config" => "cloth-config",
        "owo" => "owo-lib",
        "kotlinforforge" => "kotlin-for-forge",
        "yet_another_config_lib_v3" | "yet-another-config-lib" | "yacl" => "yacl",
        "architectury" => "architectury-api",
        "geckolib3" | "geckolib4" => "geckolib",
        "playeranimator" => "playeranimator",
        "forgeconfigapiport" => "forge-config-api-port",
        "puzzleslib" => "puzzles-lib",
        "balm-fabric" | "balm-forge" | "balm-neoforge" => "balm",
        "supermartijn642corelib" => "supermartijn642s-core-lib",
        "ftblibrary" => "ftb-library",
        "resourcefullib" => "resourceful-lib",
        "creativecore" => "creativecore",
        "terrablender" => "terrablender",
        other => other,
    }
    .to_string()
}

/// Fabric API modules (`fabric-networking-api-v1`, …) all come from Fabric
/// API; only its language adapters are separate mods.
fn fabric_api_module(id: &str) -> bool {
    (id.starts_with("fabric-") || id.starts_with("fabric_"))
        && !id.starts_with("fabric-language-")
        && !id.starts_with("fabric_language_")
}

/// A readable name for a missing mod id.
fn nice_id(id: &str) -> String {
    match id {
        "fabric-api" => "Fabric API".into(),
        "cloth-config" => "Cloth Config".into(),
        "architectury" => "Architectury API".into(),
        "fabric-language-kotlin" => "Fabric Language Kotlin".into(),
        "kotlinforforge" => "Kotlin for Forge".into(),
        "geckolib" => "GeckoLib".into(),
        "curios" => "Curios API".into(),
        _ => id.to_string(),
    }
}

/// Which jar loader kinds an instance with `loader` runs, and whether that
/// is only "might work".
fn runs(loader: LoaderKind, jar: LoaderKind, mc: &str) -> Option<bool> {
    use LoaderKind::*;
    match (loader, jar) {
        (a, b) if a == b => Some(true),
        (Quilt, Fabric) => Some(true),
        // NeoForge for 1.20.1 still loads Forge mods.
        (NeoForge, Forge) if parse_num(mc).is_some_and(|v| cmp_num(&v, &[1, 20, 1]).is_le()) => {
            Some(false)
        }
        _ => None,
    }
}

/// Mods that let one loader run another loader's mods:
/// `(mod id, name, loaders it runs on, loaders whose mods it brings in)`.
/// With one enabled, those mods are not reported as made for the wrong loader.
/// Only Fabric mods are brought to Forge/NeoForge: Quilt-only mods (and
/// other mismatches) are still reported.
pub const BRIDGES: [(&str, &str, &[LoaderKind], &[LoaderKind]); 4] = [
    (
        "connector",
        "Sinytra Connector",
        &[LoaderKind::Forge, LoaderKind::NeoForge],
        &[LoaderKind::Fabric],
    ),
    // Forgified Fabric API: its presence means Fabric mods are meant to run.
    (
        "fabric_api",
        "Forgified Fabric API",
        &[LoaderKind::Forge, LoaderKind::NeoForge],
        &[LoaderKind::Fabric],
    ),
    ("kilt", "Kilt", &[LoaderKind::Fabric, LoaderKind::Quilt], &[LoaderKind::Forge]),
    ("patchwork", "Patchwork", &[LoaderKind::Fabric], &[LoaderKind::Forge]),
];

/// Loader kinds whose mods an enabled bridge mod lets `loader` run, and the
/// bridges found.
pub fn bridged_loaders(mods: &[InstalledMod], loader: LoaderKind) -> (Vec<LoaderKind>, Vec<&'static str>) {
    let mut kinds = Vec::new();
    let mut names = Vec::new();
    for (id, name, hosts, guests) in BRIDGES {
        let present = mods
            .iter()
            .filter(|m| m.enabled)
            .any(|m| m.main_ids.iter().chain(&m.provides).any(|p| p == id));
        if present && hosts.contains(&loader) {
            kinds.extend_from_slice(guests);
            names.push(name);
        }
    }
    (kinds, names)
}

/// Does the file name carry this Minecraft version as a whole word
/// (`jei-1.21.1-neoforge-…`, `iris-…+mc1.21.1.jar`), not part of a longer
/// one (`1.21.10`)?
pub fn file_names_version(file: &str, mc: &str) -> bool {
    let f = file.to_ascii_lowercase();
    let mut start = 0;
    while let Some(i) = f[start..].find(mc) {
        let at = start + i;
        let before = f[..at].chars().last();
        let after = f[at + mc.len()..].chars().next();
        let edge_before = before.is_none_or(|c| !(c.is_ascii_digit() || c == '.'));
        // "1.21.1.jar" ends the name; "1.21.10" or "1.21.1.2" does not fit.
        let rest = &f[at + mc.len()..];
        let edge_after = after.is_none_or(|c| !c.is_ascii_digit())
            && !(rest.starts_with('.') && rest[1..].starts_with(|c: char| c.is_ascii_digit()));
        if edge_before && edge_after {
            return true;
        }
        start = at + mc.len();
    }
    false
}

/// Does the file name say which loader it is for (`…-neoforge-…`)?
pub fn file_names_loader(file: &str, loader: LoaderKind) -> bool {
    let f = file.to_ascii_lowercase();
    match loader {
        LoaderKind::NeoForge => f.contains("neoforge"),
        // "forge" but not only as part of "neoforge"
        LoaderKind::Forge => f.replace("neoforge", "").contains("forge"),
        LoaderKind::Fabric => f.contains("fabric"),
        LoaderKind::Quilt => f.contains("quilt"),
        _ => false,
    }
}

/// Installed by the launcher from Modrinth or CurseForge for this
/// instance: those only offer versions listed for its Minecraft version
/// and loader, which is a better answer than a jar's own (sometimes
/// wrong) version range.
fn vouched(m: &InstalledMod) -> bool {
    m.record.as_ref().is_some_and(|r| r.source != crate::mods::Source::Local && !r.version_id.is_empty())
}

/// Loaders the checker understands. Others (vanilla, ModLoader, OptiFine)
/// give no issues.
pub fn supported(loader: LoaderKind) -> bool {
    matches!(
        loader,
        LoaderKind::Fabric | LoaderKind::Quilt | LoaderKind::Forge | LoaderKind::NeoForge
    )
}

/// Check an instance's mods. Disabled jars only matter as the fix for a
/// missing dependency. Problems come first.
pub fn check(mods: &[InstalledMod], loader: LoaderKind, mc: &str) -> Vec<Issue> {
    let mut out = Vec::new();
    if !supported(loader) {
        return out;
    }
    let mc_known = parse_num(mc).is_some();
    let name = |m: &InstalledMod| m.name.clone();
    // Sinytra Connector and similar: their guest loader's mods run too.
    let (bridged, bridge_names) = bridged_loaders(mods, loader);
    let runs = |loader: LoaderKind, jar: LoaderKind, mc: &str| -> Option<bool> {
        runs(loader, jar, mc).or_else(|| bridged.contains(&jar).then_some(true))
    };

    // 1. Loader.
    let mut usable: Vec<&InstalledMod> = Vec::new();
    for m in mods.iter().filter(|m| m.enabled) {
        if m.loaders.is_empty() {
            if matches!(loader, LoaderKind::Fabric | LoaderKind::Quilt) {
                out.push(Issue {
                    severity: Severity::Warning,
                    kind: IssueKind::NoMetadata,
                    title: format!("{} has no mod information", m.file),
                    detail: format!(
                        "{} loads only jars with a fabric.mod.json; this file will probably be ignored.",
                        loader.label()
                    ),
                    fixes: vec![(format!("Disable {}", m.name), Fix::Disable(m.file.clone()))],
                });
            }
            usable.push(m);
            continue;
        }
        let best = m.loaders.iter().filter_map(|k| runs(loader, *k, mc)).max();
        let made_for = m
            .loaders
            .iter()
            .map(|k| k.label())
            .collect::<Vec<_>>()
            .join(" / ");
        match best {
            Some(true) => usable.push(m),
            // Listed for this loader by the download site: no "might work".
            Some(false) if vouched(m) => usable.push(m),
            Some(false) => {
                out.push(Issue {
                    severity: Severity::Warning,
                    kind: IssueKind::WrongLoader,
                    title: format!("{} is a {made_for} mod", name(m)),
                    detail: format!(
                        "NeoForge {mc} usually loads Forge mods, but not all of them work."
                    ),
                    fixes: vec![(format!("Disable {}", m.name), Fix::Disable(m.file.clone()))],
                });
                usable.push(m);
            }
            // The download site or the file name says it is for this loader
            // (e.g. a NeoForge build whose metadata looks like Forge's).
            None if vouched(m) || file_names_loader(&m.file, loader) => usable.push(m),
            None => out.push(Issue {
                severity: Severity::Problem,
                kind: IssueKind::WrongLoader,
                title: format!("{} is a {made_for} mod", name(m)),
                detail: format!(
                    "This instance uses {}, which cannot load it. Get the {} version of the mod, or disable it.",
                    loader.label(),
                    loader.label()
                ),
                fixes: vec![
                    (format!("Disable {}", m.name), Fix::Disable(m.file.clone())),
                    (
                        format!("Find a {} version", loader.label()),
                        Fix::Search(m.name.clone()),
                    ),
                ],
            }),
        }
    }

    // What the usable jars provide: id → jars.
    let mut provided: BTreeMap<&str, Vec<&InstalledMod>> = BTreeMap::new();
    for m in &usable {
        for id in m.provides.iter().chain(&m.main_ids) {
            let e = provided.entry(id.as_str()).or_default();
            if !e.iter().any(|x| x.file == m.file) {
                e.push(m);
            }
        }
    }

    // 2. Duplicates: two jars with the same top-level mod id.
    let mut by_main: BTreeMap<&str, Vec<&InstalledMod>> = BTreeMap::new();
    for m in &usable {
        for id in m.main_ids.iter().collect::<BTreeSet<_>>() {
            by_main.entry(id.as_str()).or_default().push(m);
        }
    }
    let mut dup_seen: BTreeSet<Vec<String>> = BTreeSet::new();
    for (id, list) in &by_main {
        if list.len() < 2 {
            continue;
        }
        let files: Vec<String> = list.iter().map(|m| m.file.clone()).collect();
        if !dup_seen.insert(files.clone()) {
            continue;
        }
        let versions: Vec<String> = list
            .iter()
            .map(|m| {
                if m.version.is_empty() {
                    m.file.clone()
                } else {
                    format!("{} ({})", m.version, m.file)
                }
            })
            .collect();
        out.push(Issue {
            severity: Severity::Problem,
            kind: IssueKind::Duplicate,
            title: format!("{} is installed {} times", list[0].name, list.len()),
            detail: format!(
                "Mod id \"{id}\" comes from {}. Keep one and disable the others.",
                versions.join(", ")
            ),
            fixes: list
                .iter()
                .map(|m| (format!("Disable {}", m.file), Fix::Disable(m.file.clone())))
                .collect(),
        });
    }

    // 3. Missing / disabled dependencies, grouped by what is missing.
    let mut provided_set: BTreeSet<String> = provided.keys().map(|s| s.to_string()).collect();
    // Forgified Fabric API (for Connector) is Fabric API under another id.
    if provided_set.contains("fabric_api") {
        provided_set.insert("fabric-api".into());
    }
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for m in &usable {
        let deps: Vec<(LoaderKind, String)> = m
            .depends
            .iter()
            .filter(|(k, _)| runs(loader, *k, mc).is_some())
            .map(|(_, id)| (loader, id.clone()))
            .collect();
        for id in scan::missing(&provided_set, &deps, loader) {
            let id = if fabric_api_module(&id) { "fabric-api".to_string() } else { id };
            if id == "fabric-api" && provided_set.contains("fabric-api") {
                continue;
            }
            let e = missing.entry(id).or_default();
            if !e.contains(&m.name) {
                e.push(m.name.clone());
            }
        }
    }
    for (id, needed_by) in missing {
        let who = needed_by.join(", ");
        let disabled = mods.iter().find(|m| {
            !m.enabled
                && m.provides.iter().chain(&m.main_ids).any(|p| {
                    *p == id || (id == "fabric-api" && (p == "fabric" || p == "fabric-api"))
                })
        });
        match disabled {
            Some(d) => out.push(Issue {
                severity: Severity::Problem,
                kind: IssueKind::DisabledDependency,
                title: format!("{} is disabled", d.name),
                detail: format!("{who} need{} it.", if needed_by.len() == 1 { "s" } else { "" }),
                fixes: vec![(format!("Enable {}", d.name), Fix::Enable(d.file.clone()))],
            }),
            None => {
                // With Connector, Fabric API comes as Forgified Fabric API.
                let ffapi = id == "fabric-api" && bridge_names.contains(&"Sinytra Connector");
                let slug = if ffapi { "forgified-fabric-api".to_string() } else { modrinth_slug(&id) };
                out.push(Issue {
                    severity: Severity::Problem,
                    kind: IssueKind::MissingDependency,
                    title: format!("{} is missing", nice_id(&id)),
                    detail: format!(
                        "{who} need{} the mod \"{id}\", which is not installed.",
                        if needed_by.len() == 1 { "s" } else { "" }
                    ),
                    fixes: {
                        let label = if ffapi { "Forgified Fabric API".to_string() } else { nice_id(&id) };
                        vec![
                            (format!("Install {label} (Modrinth)"), Fix::Install(slug)),
                            ("Search…".into(), Fix::Search(label)),
                        ]
                    },
                });
            }
        }
    }

    // 4. Declared incompatibilities.
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for m in &usable {
        for (k, id, req) in &m.breaks {
            if runs(loader, *k, mc).is_none() {
                continue;
            }
            for other in provided.get(id.as_str()).into_iter().flatten() {
                if other.file == m.file {
                    continue;
                }
                // Only the versions named are refused; unknown = skip.
                if req.matches(&other.version) != Some(true) {
                    continue;
                }
                let key = if m.file < other.file {
                    (m.file.clone(), other.file.clone())
                } else {
                    (other.file.clone(), m.file.clone())
                };
                if !pairs.insert(key) {
                    continue;
                }
                let versions = match req.text().trim() {
                    "" | "*" => String::new(),
                    _ => format!(" (versions {})", req.display()),
                };
                out.push(Issue {
                    severity: Severity::Problem,
                    kind: IssueKind::Incompatible,
                    title: format!("{} and {} don't work together", m.name, other.name),
                    detail: format!(
                        "{} says it is incompatible with {}{versions}. Disable one of them.",
                        m.name, other.name
                    ),
                    fixes: vec![
                        (format!("Disable {}", other.name), Fix::Disable(other.file.clone())),
                        (format!("Disable {}", m.name), Fix::Disable(m.file.clone())),
                    ],
                });
            }
        }
    }

    // 5. Minecraft version.
    if mc_known {
        for m in &usable {
            let results: Vec<bool> = m.mc_req.iter().filter_map(|r| r.matches(mc)).collect();
            if results.is_empty() || results.iter().any(|ok| *ok) {
                continue;
            }
            // Many jars declare a range that leaves out the version they are
            // built for (JEI, Iris and More Culling for 1.21.1 say
            // "[1.21, 1.21.1)"). The download site's listing or the file name
            // wins over that.
            if vouched(m) || file_names_version(&m.file, mc) {
                continue;
            }
            let want = m
                .mc_req
                .iter()
                .map(VersionReq::display)
                .collect::<Vec<_>>()
                .join(", ");
            out.push(Issue {
                severity: Severity::Problem,
                kind: IssueKind::WrongMinecraft,
                title: format!("{} is not for Minecraft {mc}", m.name),
                detail: format!("It needs Minecraft {want}. Get the version made for {mc}, or disable it."),
                fixes: vec![
                    (format!("Disable {}", m.name), Fix::Disable(m.file.clone())),
                    (format!("Find a {mc} version"), Fix::Search(m.name.clone())),
                ],
            });
        }
    }

    out.sort_by_key(|i| i.severity);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sem(p: &str, v: &str) -> Option<bool> {
        VersionReq::Semver(p.into()).matches(v)
    }
    fn mvn(p: &str, v: &str) -> Option<bool> {
        VersionReq::Maven(p.into()).matches(v)
    }

    #[test]
    fn semver_predicates() {
        assert_eq!(sem("1.20.1", "1.20.1"), Some(true));
        assert_eq!(sem("1.20.1", "1.20.2"), Some(false));
        assert_eq!(sem("*", "1.8.9"), Some(true));
        assert_eq!(sem(">=1.20 <1.21", "1.20.4"), Some(true));
        assert_eq!(sem(">=1.20 <1.21", "1.21"), Some(false));
        assert_eq!(sem("~1.20.1", "1.20.6"), Some(true));
        assert_eq!(sem("~1.20.1", "1.21"), Some(false));
        assert_eq!(sem("1.20.x", "1.20.4"), Some(true));
        assert_eq!(sem("1.20.x", "1.21.1"), Some(false));
        assert_eq!(sem("1.19.4 || 1.20.1", "1.20.1"), Some(true));
        assert_eq!(sem(">=1.20-beta.1", "1.20"), Some(true));
        assert_eq!(sem(">=1.21.2", "26.1"), Some(true));
        assert_eq!(sem("1.20", "1.20.0"), Some(true));
        assert_eq!(sem("<0.5.0", "0.5.8+mc1.20.1"), Some(false));
        assert_eq!(sem("1.20.1", "23w13a"), None);
        assert_eq!(sem("1.20.1", "1.20.1-pre1"), Some(true));
    }

    #[test]
    fn maven_ranges() {
        assert_eq!(mvn("[1.20.1]", "1.20.1"), Some(true));
        assert_eq!(mvn("[1.20.1,1.20.2)", "1.20.2"), Some(false));
        assert_eq!(mvn("[1.20,)", "1.21.4"), Some(true));
        assert_eq!(mvn("(,1.20]", "1.20"), Some(true));
        assert_eq!(mvn("[1.18,1.19),[1.20,1.21)", "1.20.1"), Some(true));
        assert_eq!(mvn("[1.18,1.19),[1.20,1.21)", "1.19.2"), Some(false));
        assert_eq!(mvn("1.20.1", "1.19"), None, "bare version is a recommendation");
        assert_eq!(mvn("", "1.19"), Some(true));
        assert_eq!(VersionReq::Maven("[1.20,1.21)".into()).display(), "1.20 before 1.21");
        assert_eq!(VersionReq::Maven("[1.21,)".into()).display(), "1.21 or newer");
    }

    fn m(file: &str, loader: LoaderKind, id: &str) -> InstalledMod {
        InstalledMod {
            file: file.into(),
            enabled: !file.ends_with(".disabled"),
            name: id.into(),
            version: "1.0.0".into(),
            loaders: vec![loader],
            sha1: String::new(),
            size: 1,
            record: None,
            main_ids: vec![id.into()],
            provides: vec![id.into()],
            depends: Vec::new(),
            breaks: Vec::new(),
            mc_req: Vec::new(),
        }
    }

    fn kinds(issues: &[Issue]) -> Vec<IssueKind> {
        issues.iter().map(|i| i.kind).collect()
    }

    #[test]
    fn finds_each_kind_of_problem() {
        use LoaderKind::*;
        let mut sodium = m("sodium.jar", Fabric, "sodium");
        sodium.mc_req = vec![VersionReq::Semver("1.20.1".into())];
        let sodium2 = m("sodium-old.jar", Fabric, "sodium");
        let jei = m("jei-forge.jar", Forge, "jei");
        let mut iris = m("iris.jar", Fabric, "iris");
        iris.depends = vec![(Fabric, "fabric-api".into()), (Fabric, "minecraft".into())];
        let mut extra = m("extra.jar", Fabric, "sodium-extra");
        extra.depends = vec![(Fabric, "fabric-resource-loader-v0".into()), (Fabric, "cloth-config2".into())];
        let cloth = m("cloth.jar.disabled", Fabric, "cloth-config2");
        let mut opti = m("optifabric.jar", Fabric, "optifabric");
        opti.breaks = vec![(Fabric, "sodium".into(), VersionReq::Semver("*".into()))];
        let mut old = m("old.jar", Fabric, "oldmod");
        old.mc_req = vec![VersionReq::Semver("1.16.5".into())];

        let all = vec![sodium, sodium2, jei, iris, extra, cloth, opti, old];
        let issues = check(&all, Fabric, "1.20.1");
        let k = kinds(&issues);
        assert!(k.contains(&IssueKind::Duplicate), "{issues:#?}");
        assert!(k.contains(&IssueKind::WrongLoader));
        assert!(k.contains(&IssueKind::Incompatible));
        assert!(k.contains(&IssueKind::WrongMinecraft));
        let missing: Vec<&Issue> = issues.iter().filter(|i| i.kind == IssueKind::MissingDependency).collect();
        assert_eq!(missing.len(), 1, "fabric modules collapse to Fabric API: {missing:#?}");
        assert!(missing[0].fixes.contains(&("Install Fabric API (Modrinth)".into(), Fix::Install("fabric-api".into()))));
        assert!(missing[0].detail.contains("iris") && missing[0].detail.contains("sodium-extra"));
        let disabled: Vec<&Issue> = issues.iter().filter(|i| i.kind == IssueKind::DisabledDependency).collect();
        assert_eq!(disabled[0].fixes[0].1, Fix::Enable("cloth.jar.disabled".into()));
        // The Forge mod's needs are not checked, and minecraft is never missing.
        assert!(!issues.iter().any(|i| i.title.contains("minecraft")));
        assert!(issues.windows(2).all(|w| w[0].severity <= w[1].severity));
    }

    #[test]
    fn clean_instance_has_no_issues() {
        use LoaderKind::*;
        let mut api = m("fabric-api.jar", Fabric, "fabric-api");
        api.provides.push("fabric-resource-loader-v0".into());
        let mut iris = m("iris.jar", Fabric, "iris");
        iris.depends = vec![(Fabric, "fabric-api".into()), (Fabric, "fabric-resource-loader-v0".into())];
        iris.mc_req = vec![VersionReq::Semver(">=1.20 <1.21".into())];
        let mut opti = m("optifabric.jar.disabled", Fabric, "optifabric");
        opti.breaks = vec![(Fabric, "iris".into(), VersionReq::Semver("*".into()))];
        let fab_on_quilt = m("quilt-ok.jar", Fabric, "qmod");
        assert!(check(&[api.clone(), iris.clone(), opti.clone()], Fabric, "1.20.4").is_empty());
        assert!(check(&[api, iris, fab_on_quilt], Quilt, "1.20.1").is_empty());
        // Unsupported loaders are not checked.
        assert!(check(&[m("x.jar", Forge, "x")], LoaderKind::ModLoader, "1.5.2").is_empty());
    }

    #[test]
    fn breaks_only_named_versions() {
        use LoaderKind::*;
        let mut a = m("a.jar", Fabric, "a");
        a.breaks = vec![(Fabric, "b".into(), VersionReq::Semver("<1.0.0".into()))];
        let b = m("b.jar", Fabric, "b"); // version 1.0.0: allowed
        assert!(check(&[a, b], Fabric, "1.20.1").is_empty());
    }

    #[test]
    fn connectors_let_other_loaders_mods_run() {
        use LoaderKind::*;
        let mut sodium = m("sodium.jar", Fabric, "sodium");
        sodium.depends = vec![(Fabric, "fabric-api".into())];
        let jei = m("jei.jar", Forge, "jei");
        // Without Sinytra Connector a Fabric mod on NeoForge is a problem…
        let i = check(&[sodium.clone()], NeoForge, "1.21.1");
        assert!(i.iter().any(|x| x.kind == IssueKind::WrongLoader));
        // …with it, it is not, and Fabric API is fetched as Forgified Fabric API.
        let connector = m("connector.jar", NeoForge, "connector");
        let i = check(&[sodium.clone(), connector.clone()], NeoForge, "1.21.1");
        assert!(!i.iter().any(|x| x.kind == IssueKind::WrongLoader), "{i:#?}");
        let missing = i.iter().find(|x| x.kind == IssueKind::MissingDependency).unwrap();
        assert_eq!(missing.fixes[0].1, Fix::Install("forgified-fabric-api".into()));
        let ffapi = m("ffapi.jar", NeoForge, "fabric_api");
        assert!(check(&[sodium.clone(), connector.clone(), ffapi], NeoForge, "1.21.1").is_empty());
        // A disabled connector doesn't count, and it only works on its own loaders.
        let off = m("connector.jar.disabled", NeoForge, "connector");
        assert!(check(&[sodium.clone(), off], NeoForge, "1.21.1").iter().any(|x| x.kind == IssueKind::WrongLoader));
        assert!(check(&[jei.clone(), connector], Fabric, "1.21.1").iter().any(|x| x.kind == IssueKind::WrongLoader));
        // Forgified Fabric API alone: Fabric mods are fine, Quilt-only ones aren't.
        let ffapi = m("ffapi.jar", NeoForge, "fabric_api");
        let quilt_only = m("q.jar", Quilt, "qmod");
        let i = check(&[sodium.clone(), ffapi.clone()], NeoForge, "1.21.1");
        assert!(i.is_empty(), "{i:#?}");
        let i = check(&[sodium.clone(), ffapi, quilt_only.clone()], NeoForge, "1.21.1");
        assert_eq!(i.iter().filter(|x| x.kind == IssueKind::WrongLoader).count(), 1);
        assert!(i[0].title.contains("qmod"));
        // Fabric with a Quilt-only mod is still a problem.
        assert!(check(&[quilt_only], Fabric, "1.21.1").iter().any(|x| x.kind == IssueKind::WrongLoader));
        // Kilt runs Forge mods on Fabric and Quilt.
        let kilt = m("kilt.jar", Fabric, "kilt");
        assert!(check(&[jei.clone(), kilt.clone()], Fabric, "1.20.1").is_empty());
        assert!(check(&[jei, kilt], Quilt, "1.20.1").is_empty());
    }

    #[test]
    fn site_listing_and_file_name_beat_a_wrong_range() {
        use LoaderKind::*;
        // The real JEI for 1.21.1 declares "[1.21, 1.21.1)".
        let mut jei = m("jei-1.21.1-neoforge-19.76.1.484.jar", NeoForge, "jei");
        jei.mc_req = vec![VersionReq::Maven("[1.21, 1.21.1)".into())];
        assert!(check(std::slice::from_ref(&jei), NeoForge, "1.21.1").is_empty());
        let mut iris = m("iris-neoforge-1.8.14-beta.1+mc1.21.1.jar", NeoForge, "iris");
        iris.mc_req = jei.mc_req.clone();
        assert!(check(&[iris], NeoForge, "1.21.1").is_empty());
        // No hint in the name: installed by the launcher from Modrinth counts.
        let mut plain = m("plain.jar", NeoForge, "plain");
        plain.mc_req = jei.mc_req.clone();
        assert_eq!(check(std::slice::from_ref(&plain), NeoForge, "1.21.1").len(), 1);
        plain.record = Some(crate::mods::ModRecord {
            file: "plain.jar".into(),
            source: crate::mods::Source::Modrinth,
            project_id: "p".into(),
            version_id: "v".into(),
            ..Default::default()
        });
        assert!(check(&[plain], NeoForge, "1.21.1").is_empty());
        // A real mismatch is still reported: a 1.20.1 jar on 1.21.1.
        let mut old = m("oldmod-1.20.1-neoforge.jar", NeoForge, "old");
        old.mc_req = vec![VersionReq::Maven("[1.20.1]".into())];
        assert_eq!(check(&[old], NeoForge, "1.21.1")[0].kind, IssueKind::WrongMinecraft);
        // MezzConfig's NeoForge build has Forge-looking metadata.
        let mezz = m("mezz_config-1.21.1-neoforge-0.7.4-standalone.jar", Forge, "mezz_config");
        assert!(check(std::slice::from_ref(&mezz), NeoForge, "1.21.1").is_empty());
        assert!(!check(&[m("sodium-fabric-0.6.jar", Fabric, "sodium")], NeoForge, "1.21.1").is_empty());
    }

    #[test]
    fn version_and_loader_in_file_names() {
        assert!(file_names_version("jei-1.21.1-neoforge-19.jar", "1.21.1"));
        assert!(file_names_version("iris-neoforge-1.8.14+mc1.21.1.jar", "1.21.1"));
        assert!(file_names_version("x-1.21.1.jar", "1.21.1"));
        assert!(!file_names_version("x-1.21.10-fabric.jar", "1.21.1"));
        assert!(!file_names_version("x-11.21.1.jar", "1.21.1"));
        assert!(!file_names_version("x-1.21.1.2.jar", "1.21.1"));
        assert!(file_names_loader("a-neoforge.jar", LoaderKind::NeoForge));
        assert!(!file_names_loader("a-neoforge.jar", LoaderKind::Forge));
        assert!(file_names_loader("a-forge-1.jar", LoaderKind::Forge));
    }

    #[test]
    fn neoforge_with_forge_mods() {
        use LoaderKind::*;
        let f = m("f.jar", Forge, "f");
        let i = check(std::slice::from_ref(&f), NeoForge, "1.20.1");
        assert_eq!(i[0].severity, Severity::Warning);
        let i = check(&[f], NeoForge, "1.21.1");
        assert_eq!(i[0].severity, Severity::Problem);
    }
}
