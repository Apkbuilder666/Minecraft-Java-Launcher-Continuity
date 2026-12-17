//! ModLoader dependency finder (experimental). Old ModLoader mods (Beta to
//! 1.6) don't list what they need, so this reads each archive in an
//! instance's `mods/` folder and looks for:
//! - classes it uses but doesn't contain (`BaseModMp` → ModLoaderMP,
//!   `PlayerBase` → PlayerAPI, `forge/…` → Minecraft Forge, …),
//! - sound folders the AudioMod reads (`resources/mod/music`, …),
//! - libraries named in its own readme,
//! - whether it is a "jar mod" (it replaces Minecraft's own classes),
//!
//! and tells which needs are bundled, provided by another file in the
//! folder, or missing, with where to get them. Files are also identified
//! by checksum on Modrinth (and on CurseForge with an API key).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::{modrinth, Loaders, Result};

/// One classic library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Library {
    pub id: &'static str,
    pub name: &'static str,
    /// Mods can work without it (an add-on they use if it is there).
    pub optional: bool,
    /// Top-level class names that belong to it.
    pub classes: &'static [&'static str],
    /// Package prefixes that belong to it.
    pub packages: &'static [&'static str],
    /// Words a readme would use for it (lowercase, whole words).
    pub readme: &'static [&'static str],
    /// `https://mcarchive.net/mods/<slug>`.
    pub mcarchive: &'static str,
    /// Modrinth project slug, if it is there.
    pub modrinth: Option<&'static str>,
}

pub const LIBRARIES: &[Library] = &[
    Library {
        id: "modloadermp",
        name: "ModLoaderMP",
        optional: false,
        classes: &["ModLoaderMp", "BaseModMp", "Packet230ModLoader", "NetClientHandlerEntity", "mod_ModLoaderMp"],
        packages: &[],
        readme: &["modloadermp", "modloader mp", "mlmp"],
        mcarchive: "modloadermp",
        modrinth: Some("modloadermp"),
    },
    Library {
        id: "playerapi",
        name: "PlayerAPI",
        optional: false,
        classes: &["PlayerAPI", "PlayerBase", "ServerPlayerAPI", "ServerPlayerBase", "PlayerBaseSorter"],
        packages: &["api/player/"],
        readme: &["playerapi", "player api"],
        mcarchive: "playerapi",
        modrinth: None,
    },
    Library {
        id: "shockahpi",
        name: "ShockAhPI",
        optional: false,
        classes: &["SAPI", "mod_SAPI", "PlayerBaseSAPI"],
        packages: &[],
        readme: &["shockahpi", "shockah's api", "shockahs api", "sapi"],
        mcarchive: "shockahpi",
        modrinth: None,
    },
    Library {
        id: "guiapi",
        name: "GuiAPI",
        optional: false,
        classes: &["GuiApiHelper", "ModSettings", "ModSettingScreen", "WidgetSimplewindow", "GuiModScreen", "WidgetFactory"],
        packages: &["de/matthiasmann/twl/"],
        readme: &["guiapi", "gui api"],
        mcarchive: "guiapi",
        modrinth: None,
    },
    Library {
        id: "audiomod",
        name: "AudioMod",
        optional: false,
        classes: &["CodecMus", "mod_AudioMod"],
        packages: &[],
        readme: &["audiomod", "audio mod"],
        mcarchive: "audiomod",
        modrinth: None,
    },
    Library {
        id: "forge",
        name: "Minecraft Forge (old)",
        optional: false,
        classes: &["mod_MinecraftForge"],
        packages: &["forge/", "net/minecraft/src/forge/", "cpw/mods/fml/", "net/minecraftforge/"],
        readme: &["minecraft forge", "minecraftforge", "forge api", "forgeapi"],
        mcarchive: "minecraftforge",
        modrinth: None,
    },
    Library {
        id: "nei",
        name: "Not Enough Items",
        optional: true,
        classes: &["mod_NotEnoughItems"],
        packages: &["codechicken/nei/"],
        readme: &["not enough items", "notenoughitems"],
        mcarchive: "nei",
        modrinth: None,
    },
    Library {
        id: "toomanyitems",
        name: "TooManyItems",
        optional: true,
        classes: &["mod_TooManyItems", "TMIUtils", "TMIConfig"],
        packages: &[],
        readme: &["toomanyitems", "too many items"],
        mcarchive: "toomanyitems",
        modrinth: None,
    },
];

/// ModLoader itself (the instance has it).
const MODLOADER_CLASSES: [&str; 3] = ["ModLoader", "BaseMod", "MLProp"];

fn library(id: &str) -> &'static Library {
    LIBRARIES.iter().find(|l| l.id == id).expect("known library")
}

impl Library {
    fn owns(&self, class: &str) -> bool {
        self.classes.contains(&class) || self.packages.iter().any(|p| class.starts_with(p))
    }

    pub fn mcarchive_url(&self) -> String {
        format!("https://mcarchive.net/mods/{}", self.mcarchive)
    }
}

// ------------------------------------------------------------ archives

/// What one archive contains, as far as the finder cares.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Contents {
    /// Classes it contains (names relative to where its classes start).
    pub defined: BTreeSet<String>,
    /// Classes its code uses.
    pub used: BTreeSet<String>,
    /// Folder that wraps everything (`Aether_1.04/Jar/`), if any.
    pub wrapper: Option<String>,
    /// It replaces Minecraft's own (obfuscated) classes.
    pub jar_mod: bool,
    /// Has sound folders the AudioMod plays (`resources/mod/music`).
    pub audiomod_sounds: bool,
    /// Text of its readme files (lowercase).
    pub readme: String,
    /// Archives inside it.
    pub nested: Vec<String>,
    /// It also targets newer loaders (fabric.mod.json, plugin.yml): loader
    /// classes it uses are then optional.
    pub multi_loader: bool,
    /// It is in the instance's jar mods list (merged into the game jar),
    /// not `mods/`.
    pub in_jarmods: bool,
}

/// Class names a class file uses (from its constant pool).
pub fn class_refs(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    if data.len() < 10 || data[..4] != [0xca, 0xfe, 0xba, 0xbe] {
        return out;
    }
    let count = u16::from_be_bytes([data[8], data[9]]) as usize;
    let mut i = 10;
    let mut utf: HashMap<usize, String> = HashMap::new();
    let mut classes: Vec<usize> = Vec::new();
    let mut k = 1;
    let rd16 = |i: usize| data.get(i..i + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize);
    while k < count {
        let Some(&tag) = data.get(i) else { break };
        match tag {
            1 => {
                let Some(len) = rd16(i + 1) else { break };
                let Some(bytes) = data.get(i + 3..i + 3 + len) else { break };
                utf.insert(k, String::from_utf8_lossy(bytes).into_owned());
                i += 3 + len;
            }
            3 | 4 => i += 5,
            5 | 6 => {
                i += 9;
                k += 1;
            }
            7 => {
                let Some(idx) = rd16(i + 1) else { break };
                classes.push(idx);
                i += 3;
            }
            8 | 16 | 19 | 20 => i += 3,
            9..=12 | 17 | 18 => i += 5,
            15 => i += 4,
            _ => break,
        }
        k += 1;
    }
    for c in classes {
        if let Some(n) = utf.get(&c) {
            out.push(n.trim_start_matches('[').trim_start_matches('L').trim_end_matches(';').to_string());
        }
    }
    // Types in field and method descriptors: Lname;
    for s in utf.values() {
        let mut rest = s.as_str();
        while let Some(i) = rest.find('L') {
            let after = &rest[i + 1..];
            match after.find(';') {
                Some(j) if j > 0 && after[..j].chars().all(|c| c.is_alphanumeric() || "/$_".contains(c)) => {
                    out.push(after[..j].to_string());
                    rest = &after[j + 1..];
                }
                _ => rest = after,
            }
        }
    }
    out
}

/// Obfuscated vanilla class names: no package, 1–3 lowercase letters.
fn looks_obfuscated(class: &str) -> bool {
    !class.contains('/') && (1..=3).contains(&class.len()) && class.chars().all(|c| c.is_ascii_lowercase())
}

const MAX_ENTRY: u64 = 32 * 1024 * 1024;

/// Read an archive (zip or jar), and the archives inside it.
pub fn read_archive(bytes: &[u8]) -> Option<Contents> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let names: Vec<String> = z.file_names().map(str::to_string).collect();
    let class_names: Vec<&String> = names.iter().filter(|n| n.ends_with(".class")).collect();
    // Where the classes start: the folder of the mod_ class, else the
    // shallowest class.
    // A folder named as the game jar's contents (`Aether/Jar/`,
    // `MINECRAFT-JAR/`) is where the classes start, as the jar mod builder
    // sees it.
    let (named_root, named) = crate::jarmods::jar_root(&names);
    let base = if named {
        named_root
    } else {
        class_names
            .iter()
            .filter(|n| n.rsplit('/').next().is_some_and(|f| f.starts_with("mod_")))
            .chain(class_names.iter())
            .map(|n| n.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default())
            .min_by_key(|d| d.matches('/').count())
            .unwrap_or_default()
    };
    let mut c = Contents {
        wrapper: (!base.is_empty() && !base.contains("net/") && !base.contains("com/")).then(|| base.clone()),
        jar_mod: named,
        ..Default::default()
    };
    for n in &names {
        let lower = n.to_ascii_lowercase();
        if lower.contains("mod/music/") || lower.contains("mod/sound/") || lower.contains("mod/streaming/") {
            c.audiomod_sounds = true;
        }
        if lower.ends_with("fabric.mod.json") || lower.ends_with("plugin.yml") || lower.ends_with("quilt.mod.json") {
            c.multi_loader = true;
        }
        if lower.contains("minecraft-jar/") || lower.contains("minecraft.jar/") {
            c.jar_mod = true;
        }
    }
    let mut nested = Vec::new();
    for i in 0..z.len() {
        let Ok(mut e) = z.by_index(i) else { continue };
        if e.is_dir() || e.size() > MAX_ENTRY {
            continue;
        }
        let name = e.name().to_string();
        let lower = name.to_ascii_lowercase();
        if let Some(rel) = name.strip_suffix(".class") {
            let rel = rel.strip_prefix(base.as_str()).unwrap_or(rel).to_string();
            if looks_obfuscated(&rel) {
                c.jar_mod = true;
            }
            let mut data = Vec::new();
            if e.read_to_end(&mut data).is_ok() {
                c.used.extend(class_refs(&data));
            }
            c.defined.insert(rel);
        } else if (lower.ends_with(".txt") || lower.rsplit('/').next().is_some_and(|f| f.starts_with("readme")))
            && e.size() < 512 * 1024
        {
            let mut s = String::new();
            if e.read_to_string(&mut s).is_ok() {
                c.readme.push_str(&s.to_lowercase());
                c.readme.push('\n');
            }
        } else if lower.ends_with(".zip") || lower.ends_with(".jar") {
            let mut data = Vec::new();
            if e.read_to_end(&mut data).is_ok() {
                nested.push((name, data));
            }
        }
    }
    // Archives inside (Equivalent Exchange ships its mod as mods/x.zip).
    for (name, data) in nested {
        if let Some(inner) = read_archive(&data) {
            c.defined.extend(inner.defined);
            c.used.extend(inner.used);
            c.jar_mod |= inner.jar_mod;
            c.audiomod_sounds |= inner.audiomod_sounds;
            c.readme.push_str(&inner.readme);
            c.multi_loader |= inner.multi_loader;
            c.nested.push(name);
        }
    }
    let defined = c.defined.clone();
    c.used.retain(|u| !defined.contains(u) && !u.starts_with("java/") && !u.starts_with("javax/"));
    Some(c)
}

/// Is this archive a Risugami's ModLoader mod (has a `mod_*.class`)?
pub fn is_modloader_mod(bytes: &[u8]) -> bool {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).is_ok_and(|z| {
        z.file_names().any(|n| {
            n.ends_with(".class") && n.rsplit('/').next().is_some_and(|f| f.starts_with("mod_"))
        })
    })
}

/// Does `text` mention `word` as a whole word?
fn mentions(text: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(i) = text[start..].find(word) {
        let at = start + i;
        let before = text[..at].chars().last();
        let after = text[at + word.len()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
        if edge(before) && edge(after) {
            return true;
        }
        start = at + word.len();
    }
    false
}

// ------------------------------------------------------------- findings

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// The mod carries it inside.
    Bundled,
    /// Another file in the folder has it.
    InFolder(String),
    /// A jar mod in the instance's jar mods list has it (maybe bundled
    /// inside, like the Aether's ModLoaderMP).
    InJarMods(String),
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub library: &'static Library,
    pub status: Status,
    /// Why we think so ("uses BaseModMp", "its readme names it").
    pub evidence: Vec<String>,
    /// Only a guess (e.g. a multi-loader mod's optional integration).
    pub optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identified {
    pub source: &'static str,
    pub title: String,
    pub version: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub file: String,
    pub identified: Option<Identified>,
    pub needs: Vec<Need>,
    pub jar_mod: bool,
    pub wrapper: Option<String>,
    pub nested: Vec<String>,
    /// Unknown classes it uses that no library here explains (a hint of
    /// other dependencies).
    pub unknown: Vec<String>,
    pub unreadable: bool,
    /// The file is in the jar mods list (`file` is then `jarmods/<name>`).
    pub in_jarmods: bool,
}

/// Work out each file's needs. `files` are `(file name, contents)`.
pub fn analyze(files: &[(String, Option<Contents>)]) -> Vec<Finding> {
    // What every file provides, to find needs met by another file.
    let provides = |lib: &Library, c: &Contents| c.defined.iter().any(|d| lib.owns(d));
    files
        .iter()
        .map(|(file, contents)| {
            let Some(c) = contents else {
                return Finding {
                    file: file.clone(),
                    identified: None,
                    needs: Vec::new(),
                    jar_mod: false,
                    wrapper: None,
                    nested: Vec::new(),
                    unknown: Vec::new(),
                    unreadable: true,
                    in_jarmods: file.starts_with("jarmods/"),
                };
            };
            let mut needs: BTreeMap<&str, Need> = BTreeMap::new();
            let mut note = |lib: &'static Library, why: String, optional: bool| {
                let e = needs.entry(lib.id).or_insert_with(|| Need {
                    library: lib,
                    status: Status::Missing,
                    evidence: Vec::new(),
                    optional,
                });
                e.optional &= optional;
                if !e.evidence.contains(&why) {
                    e.evidence.push(why);
                }
            };
            for lib in LIBRARIES {
                let used: Vec<&String> = c.used.iter().filter(|u| lib.owns(u)).collect();
                if let Some(first) = used.first() {
                    let loader_api = lib.id == "forge";
                    note(lib, format!("uses {}", first.replace('/', ".")), lib.optional || (loader_api && c.multi_loader));
                }
                if provides(lib, c) {
                    note(lib, "comes inside this mod".into(), lib.optional);
                }
                if lib.readme.iter().any(|w| mentions(&c.readme, w)) {
                    note(lib, "its readme names it".into(), lib.optional);
                }
            }
            if c.audiomod_sounds {
                note(library("audiomod"), "has music for the AudioMod (resources/mod/…)".into(), false);
            }
            let mut needs: Vec<Need> = needs.into_values().collect();
            for n in &mut needs {
                n.status = if provides(n.library, c) {
                    Status::Bundled
                } else if let Some((other, _)) = files.iter().find(|(f, oc)| {
                    f != file && oc.as_ref().is_some_and(|oc| oc.in_jarmods && provides(n.library, oc))
                }) {
                    // In the jar mods list: merged into the game jar, from
                    // inside its wrapper folder too (the Aether's bundled
                    // ModLoaderMP counts).
                    Status::InJarMods(other.trim_start_matches("jarmods/").to_string())
                } else if let Some((other, _)) = files
                    .iter()
                    // Classes inside a wrapper folder (a download with the
                    // mod in Jar/ or MINECRAFT-JAR/) in mods/ aren't the
                    // library installed, so those files don't count as
                    // providers. Jar mods do: most of these libraries are.
                    .find(|(f, oc)| {
                        f != file && oc.as_ref().is_some_and(|oc| !oc.in_jarmods && oc.wrapper.is_none() && provides(n.library, oc))
                    })
                {
                    Status::InFolder(other.clone())
                } else {
                    Status::Missing
                };
            }
            needs.sort_by_key(|n| (n.status != Status::Missing, n.optional, n.library.name));
            // Unknown outside classes: not vanilla-looking, not ModLoader,
            // not a known library, not provided by another file.
            let mut unknown: Vec<String> = c
                .used
                .iter()
                .filter(|u| u.contains('/') && !u.starts_with("net/minecraft/") && !u.starts_with("org/lwjgl") && !u.starts_with("paulscode"))
                .filter(|u| !LIBRARIES.iter().any(|l| l.owns(u)))
                .filter(|u| !files.iter().any(|(_, oc)| oc.as_ref().is_some_and(|oc| oc.defined.contains(*u))))
                .map(|u| u.rsplit_once('/').map(|(p, _)| p.replace('/', ".")).unwrap_or_default())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .filter(|p| !p.is_empty()
                    && !["com.google", "org.apache", "sun.", "com.sun", "org.w3c", "org.xml", "org.omg", "org.ietf", "jdk."]
                        .iter()
                        .any(|b| p.starts_with(b)))
                .collect();
            unknown.truncate(6);
            let _ = MODLOADER_CLASSES;
            Finding {
                file: file.clone(),
                identified: None,
                needs,
                jar_mod: c.jar_mod,
                wrapper: c.wrapper.clone(),
                nested: c.nested.clone(),
                unknown: if c.multi_loader { Vec::new() } else { unknown },
                unreadable: false,
                in_jarmods: c.in_jarmods,
            }
        })
        .collect()
}

// -------------------------------------------------------- identification

/// CurseForge's file fingerprint: MurmurHash2 (seed 1) of the file with
/// tabs, line feeds, carriage returns and spaces left out.
pub fn curseforge_fingerprint(bytes: &[u8]) -> u32 {
    let data: Vec<u8> = bytes.iter().copied().filter(|b| !matches!(b, 9 | 10 | 13 | 32)).collect();
    const M: u32 = 0x5bd1_e995;
    let mut h: u32 = 1 ^ data.len() as u32;
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let rest = chunks.remainder();
    if !rest.is_empty() {
        for (i, b) in rest.iter().enumerate() {
            h ^= (*b as u32) << (8 * i);
        }
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^ (h >> 15)
}

/// Look the files up by checksum: Modrinth always, CurseForge with a key.
/// `files` are `(file name, bytes)`. Returns file name → what it is.
pub async fn identify(l: &Loaders, curseforge_key: Option<&str>, files: &[(String, Vec<u8>)]) -> Result<HashMap<String, Identified>> {
    let mut out = HashMap::new();
    if l.http().is_offline() || files.is_empty() {
        return Ok(out);
    }
    let sha: Vec<(String, String)> = files.iter().map(|(n, b)| (n.clone(), mclaunch_download::hash::sha1_bytes(b))).collect();
    let body = serde_json::json!({ "hashes": sha.iter().map(|(_, h)| h).collect::<Vec<_>>(), "algorithm": "sha1" });
    let resp = l.http().client().post(format!("{}/version_files", modrinth::API)).json(&body).send().await;
    if let Ok(r) = resp {
        let found: serde_json::Value = r.json().await.unwrap_or_default();
        let ids: BTreeSet<String> = found
            .as_object()
            .map(|o| o.values().filter_map(|v| v.get("project_id").and_then(|p| p.as_str()).map(str::to_string)).collect())
            .unwrap_or_default();
        let projects: serde_json::Value = if ids.is_empty() {
            serde_json::Value::Null
        } else {
            let q = serde_json::to_string(&ids).unwrap_or_default();
            l.http()
                .get_json(&format!("{}/projects?ids={}", modrinth::API, crate::url_encode(&q)))
                .await
                .unwrap_or_default()
        };
        for (name, h) in &sha {
            let Some(v) = found.get(h) else { continue };
            let pid = v.get("project_id").and_then(|p| p.as_str()).unwrap_or_default();
            let p = projects.as_array().and_then(|a| a.iter().find(|p| p.get("id").and_then(|i| i.as_str()) == Some(pid)));
            let title = p.and_then(|p| p.get("title")).and_then(|t| t.as_str()).unwrap_or(pid).to_string();
            let slug = p.and_then(|p| p.get("slug")).and_then(|t| t.as_str()).unwrap_or(pid).to_string();
            out.insert(
                name.clone(),
                Identified {
                    source: "Modrinth",
                    title,
                    version: v.get("version_number").and_then(|x| x.as_str()).unwrap_or_default().to_string(),
                    url: format!("https://modrinth.com/mod/{slug}"),
                },
            );
        }
    }
    // CurseForge: only with a key, for what Modrinth didn't know.
    if let Some(key) = curseforge_key.filter(|k| !k.trim().is_empty()) {
        let rest: Vec<(String, u32)> = files
            .iter()
            .filter(|(n, _)| !out.contains_key(n))
            .map(|(n, b)| (n.clone(), curseforge_fingerprint(b)))
            .collect();
        if !rest.is_empty() {
            let body = serde_json::json!({ "fingerprints": rest.iter().map(|(_, f)| f).collect::<Vec<_>>() });
            let resp = l
                .http()
                .client()
                .post(format!("{}/fingerprints/432", crate::mods::CF_API))
                .header("x-api-key", key.trim())
                .json(&body)
                .send()
                .await;
            if let Ok(r) = resp {
                let v: serde_json::Value = r.json().await.unwrap_or_default();
                let matches = v.pointer("/data/exactMatches").and_then(|m| m.as_array()).cloned().unwrap_or_default();
                for m in matches {
                    let fp = m.pointer("/file/fileFingerprint").and_then(|f| f.as_u64()).unwrap_or(0) as u32;
                    let mod_id = m.get("id").and_then(|i| i.as_u64()).unwrap_or(0);
                    if let Some((name, _)) = rest.iter().find(|(_, f)| *f == fp) {
                        let display = m.pointer("/file/displayName").and_then(|d| d.as_str()).unwrap_or_default().to_string();
                        out.insert(
                            name.clone(),
                            Identified {
                                source: "CurseForge",
                                title: display.clone(),
                                version: display,
                                url: format!("https://www.curseforge.com/projects/{mod_id}"),
                            },
                        );
                    }
                }
            }
        }
    }
    Ok(out)
}

/// The archives in a `mods/` folder (enabled ones).
pub fn mod_files(mods_dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(mods_dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .map(|e| e.to_string_lossy().to_ascii_lowercase())
                            .is_some_and(|e| e == "zip" || e == "jar")
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// Scan a `mods/` folder and identify its files (the whole finder).
pub async fn scan_folder(l: &Loaders, curseforge_key: Option<&str>, mods_dir: &Path) -> Result<Vec<Finding>> {
    scan(l, curseforge_key, mods_dir, None).await
}

/// Scan an instance: `mods/` and the enabled jar mods (shown as
/// `jarmods/<name>`).
pub async fn scan_instance(l: &Loaders, curseforge_key: Option<&str>, instance_dir: &Path) -> Result<Vec<Finding>> {
    scan(l, curseforge_key, &instance_dir.join("mods"), Some(instance_dir)).await
}

async fn scan(l: &Loaders, curseforge_key: Option<&str>, mods_dir: &Path, instance_dir: Option<&Path>) -> Result<Vec<Finding>> {
    let paths = mod_files(mods_dir);
    let mut read: Vec<(String, Vec<u8>)> = paths
        .iter()
        .filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), std::fs::read(p).ok()?)))
        .collect();
    if let Some(inst) = instance_dir {
        for m in crate::jarmods::list(inst).into_iter().filter(|m| m.enabled) {
            if let Ok(b) = std::fs::read(crate::jarmods::dir(inst).join(&m.file)) {
                read.push((format!("jarmods/{}", m.name), b));
            }
        }
    }
    let contents: Vec<(String, Option<Contents>)> = {
        let read = read.clone();
        tokio::task::spawn_blocking(move || {
            read.iter()
                .map(|(n, b)| {
                    let c = read_archive(b).map(|mut c| {
                        c.in_jarmods = n.starts_with("jarmods/");
                        c
                    });
                    (n.clone(), c)
                })
                .collect()
        })
        .await
        .map_err(|e| crate::LoaderError::Failed(e.to_string()))?
    };
    let mut findings = analyze(&contents);
    let ids = identify(l, curseforge_key, &read).await.unwrap_or_default();
    for f in &mut findings {
        f.identified = ids.get(&f.file).cloned();
    }
    Ok(findings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A minimal class file that refers to the given classes.
    pub fn class_file(name: &str, uses: &[&str]) -> Vec<u8> {
        let mut pool: Vec<Vec<u8>> = Vec::new();
        let mut utf = |s: &str| {
            let mut e = vec![1u8];
            e.extend((s.len() as u16).to_be_bytes());
            e.extend(s.as_bytes());
            pool.push(e);
            pool.len() as u16
        };
        let mut classes = Vec::new();
        for n in std::iter::once(&name).chain(uses.iter()) {
            classes.push(utf(n));
        }
        for idx in classes {
            let mut e = vec![7u8];
            e.extend(idx.to_be_bytes());
            pool.push(e);
        }
        let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 50];
        out.extend(((pool.len() + 1) as u16).to_be_bytes());
        for e in pool {
            out.extend(e);
        }
        out
    }

    fn zip(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut c = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut c);
            for (n, d) in entries {
                z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(d).unwrap();
            }
            z.finish().unwrap();
        }
        c.into_inner()
    }

    #[test]
    fn reads_class_references() {
        let refs = class_refs(&class_file("mod_X", &["BaseModMp", "forge/IOreHandler"]));
        assert!(refs.contains(&"BaseModMp".to_string()));
        assert!(refs.contains(&"forge/IOreHandler".to_string()));
        assert!(class_refs(b"not a class").is_empty());
    }

    #[test]
    fn finds_needs_and_who_provides_them() {
        let mod_a = zip(&[
            ("mod_Planes.class", class_file("mod_Planes", &["BaseModMp", "ModLoader", "PlayerBase"])),
            ("readme.txt", b"Requires ModLoader, ModLoaderMP and GuiAPI.".to_vec()),
            ("resources/mod/music/song.ogg", b"x".to_vec()),
        ]);
        let mlmp = zip(&[("BaseModMp.class", class_file("BaseModMp", &[])), ("ModLoaderMp.class", class_file("ModLoaderMp", &[]))]);
        let jar_mod = zip(&[("Shiny/Jar/mod_Shiny.class", class_file("mod_Shiny", &["ModLoader"])), ("Shiny/Jar/abc.class", class_file("abc", &[]))]);
        let files = vec![
            ("planes.zip".to_string(), read_archive(&mod_a)),
            ("ModLoaderMP.zip".to_string(), read_archive(&mlmp)),
            ("shiny.zip".to_string(), read_archive(&jar_mod)),
            ("broken.zip".to_string(), read_archive(b"nope")),
        ];
        let f = analyze(&files);
        let planes = &f[0];
        let st = |id: &str| planes.needs.iter().find(|n| n.library.id == id).map(|n| n.status.clone());
        assert_eq!(st("modloadermp"), Some(Status::InFolder("ModLoaderMP.zip".into())));
        assert_eq!(st("playerapi"), Some(Status::Missing));
        assert_eq!(st("guiapi"), Some(Status::Missing), "named in the readme");
        assert_eq!(st("audiomod"), Some(Status::Missing), "music folder");
        assert_eq!(planes.needs[0].status, Status::Missing, "missing ones first");
        assert!(!planes.jar_mod);
        let shiny = &f[2];
        assert!(shiny.jar_mod, "obfuscated game class inside");
        assert_eq!(shiny.wrapper.as_deref(), Some("Shiny/Jar/"));
        assert!(f[3].unreadable);
    }

    #[test]
    fn libraries_in_jar_mods_count_as_installed() {
        // The Aether: a jar mod in a wrapper folder, with ModLoaderMP inside.
        let aether = zip(&[
            ("Aether/READ ME.txt", b"Requires AudioMod".to_vec()),
            ("Aether/Jar/mod_Aether.class", class_file("mod_Aether", &["BaseModMp"])),
            ("Aether/Jar/BaseModMp.class", class_file("BaseModMp", &[])),
            ("Aether/Jar/abc.class", class_file("abc", &[])),
        ]);
        let planes = zip(&[("mod_Planes.class", class_file("mod_Planes", &["BaseModMp", "PlayerBase"]))]);
        let player_api = zip(&[("PlayerBase.class", class_file("PlayerBase", &[])), ("dw.class", class_file("dw", &[]))]);
        let in_jarmods = |b: &[u8]| {
            read_archive(b).map(|mut c| {
                c.in_jarmods = true;
                c
            })
        };
        // In mods/, the Aether's bundled ModLoaderMP doesn't count.
        let f = analyze(&[("planes.zip".into(), read_archive(&planes)), ("aether.zip".into(), read_archive(&aether))]);
        assert!(f[0].needs.iter().all(|n| n.status == Status::Missing), "{:?}", f[0].needs);
        assert_eq!(f[1].wrapper.as_deref(), Some("Aether/Jar/"));
        assert!(f[1].jar_mod, "a Jar/ folder is a jar mod");
        // In the jar mods list it does, and so does PlayerAPI there.
        let f = analyze(&[
            ("planes.zip".into(), read_archive(&planes)),
            ("jarmods/aether.zip".into(), in_jarmods(&aether)),
            ("jarmods/PlayerAPI.zip".into(), in_jarmods(&player_api)),
        ]);
        let st = |id: &str| f[0].needs.iter().find(|n| n.library.id == id).map(|n| n.status.clone());
        assert_eq!(st("modloadermp"), Some(Status::InJarMods("aether.zip".into())));
        assert_eq!(st("playerapi"), Some(Status::InJarMods("PlayerAPI.zip".into())));
        assert!(f[1].in_jarmods);
        let aether_needs = &f[1].needs;
        assert!(aether_needs.iter().any(|n| n.library.id == "audiomod" && n.status == Status::Missing));
    }

    #[test]
    fn multi_loader_mods_dont_need_forge() {
        let m = zip(&[
            ("mod_Agenta.class", class_file("mod_Agenta", &["BaseMod", "cpw/mods/fml/common/Mod"])),
            ("fabric.mod.json", b"{}".to_vec()),
        ]);
        let f = analyze(&[("agenta.jar".to_string(), read_archive(&m))]);
        assert!(f[0].needs.iter().all(|n| n.optional), "{:?}", f[0].needs);
    }

    #[test]
    fn readme_words() {
        assert!(mentions("needs player api to run", "player api"));
        assert!(!mentions("a sapient creature", "sapi"));
        assert!(mentions("install sapi first", "sapi"));
    }

    #[test]
    fn fingerprint_skips_whitespace() {
        assert_eq!(curseforge_fingerprint(b"a b\tc\n"), curseforge_fingerprint(b"abc"));
        assert_ne!(curseforge_fingerprint(b"abc"), curseforge_fingerprint(b"abd"));
    }
}
