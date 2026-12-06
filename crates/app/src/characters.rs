//! Ready-made characters bundled with the launcher, plus reading skin packs
//! (a zip of skin PNGs) imported by the user.
//!
//! The bundled pack is `assets/characters/characters.zip`, organised as
//! `Boys_Skins/<Category>/NN_Name.png` and `Girls_Skins/<Category>/NN_Name.png`.

use std::io::{Cursor, Read};
use std::sync::OnceLock;

use crate::skin::{ArmModel, SkinImage};
use crate::views::skins::guess_arms;

const PACK: &[u8] = include_bytes!("../assets/characters/characters.zip");

/// Largest PNG accepted from a zip (skins are a few KB).
const MAX_ENTRY: u64 = 1024 * 1024;
/// Most skins taken from one zip.
const MAX_SKINS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Boys,
    Girls,
    Other,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Group::Boys => "Boys",
            Group::Girls => "Girls",
            Group::Other => "Other",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Character {
    /// Display name, e.g. `Iron Knight`.
    pub name: String,
    pub group: Group,
    /// e.g. `Fantasy`, `Everyday`.
    pub category: String,
    pub image: SkinImage,
    pub arms: ArmModel,
}

/// `Boys_Skins/Fantasy/01_Iron_Knight.png` -> `Iron Knight`.
pub fn display_name(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.strip_suffix(".png").or_else(|| file.strip_suffix(".PNG")).unwrap_or(file);
    // drop a leading "01_" / "01-" / "01 " number
    let stem = match stem.find(|c: char| !c.is_ascii_digit()) {
        Some(i) if i > 0 && stem[i..].starts_with(['_', '-', ' ']) => &stem[i + 1..],
        _ => stem,
    };
    let name = stem.replace(['_', '-'], " ");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        "Skin".into()
    } else {
        name
    }
}

fn group_of(path: &str) -> Group {
    let first = path.split('/').next().unwrap_or("").to_ascii_lowercase();
    if first.starts_with("boy") {
        Group::Boys
    } else if first.starts_with("girl") {
        Group::Girls
    } else {
        Group::Other
    }
}

fn category_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() >= 3 {
        parts[parts.len() - 2].replace('_', " ")
    } else {
        String::new()
    }
}

/// Every valid skin PNG in a zip. Bad entries are reported, not fatal.
pub fn read_zip(bytes: &[u8]) -> Result<(Vec<Character>, Vec<String>), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("not a readable zip: {e}"))?;
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for i in 0..zip.len() {
        if out.len() >= MAX_SKINS {
            errors.push(format!("only the first {MAX_SKINS} skins were read"));
            break;
        }
        let Ok(mut entry) = zip.by_index(i) else { continue };
        let Some(path) = entry.enclosed_name().map(|p| p.to_string_lossy().replace('\\', "/")) else {
            continue;
        };
        if entry.is_dir()
            || !path.to_ascii_lowercase().ends_with(".png")
            || path.split('/').any(|p| p.starts_with('.') || p == "__MACOSX")
        {
            continue;
        }
        if entry.size() > MAX_ENTRY {
            errors.push(format!("{path}: too large for a skin"));
            continue;
        }
        let mut buf = Vec::new();
        if let Err(e) = (&mut entry).take(MAX_ENTRY).read_to_end(&mut buf) {
            errors.push(format!("{path}: {e}"));
            continue;
        }
        match SkinImage::decode_png(&buf) {
            Ok(image) => {
                let arms = guess_arms(&image);
                out.push(Character {
                    name: display_name(&path),
                    group: group_of(&path),
                    category: category_of(&path),
                    image,
                    arms,
                });
            }
            Err(e) => errors.push(format!("{path}: {e}")),
        }
    }
    out.sort_by(|a, b| {
        (a.group as u8, &a.category, &a.name).cmp(&(b.group as u8, &b.category, &b.name))
    });
    Ok((out, errors))
}

/// The characters that ship with mclaunch (decoded once).
pub fn bundled() -> &'static [Character] {
    static CHARS: OnceLock<Vec<Character>> = OnceLock::new();
    CHARS.get_or_init(|| match read_zip(PACK) {
        Ok((c, _)) => c,
        Err(e) => {
            tracing::warn!(error = %e, "bundled characters could not be read");
            Vec::new()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(display_name("Boys_Skins/Fantasy/01_Iron_Knight.png"), "Iron Knight");
        assert_eq!(display_name("a/My-Cool_skin.png"), "My Cool skin");
        assert_eq!(display_name("2048.png"), "2048");
        assert_eq!(display_name("_.png"), "Skin");
    }

    #[test]
    fn bundled_pack() {
        let all = bundled();
        assert_eq!(all.len(), 140);
        let boys = all.iter().filter(|c| c.group == Group::Boys).count();
        let girls = all.iter().filter(|c| c.group == Group::Girls).count();
        assert_eq!((boys, girls), (70, 70));
        assert!(all.iter().filter(|c| c.group == Group::Girls).all(|c| c.arms == ArmModel::Slim));
        assert!(all.iter().filter(|c| c.group == Group::Boys).all(|c| c.arms == ArmModel::Classic));
        let knight = all.iter().find(|c| c.name == "Iron Knight").unwrap();
        assert_eq!(knight.category, "Fantasy");
        assert!(all.iter().all(|c| c.category == "Fantasy" || c.category == "Everyday"));
    }

    #[test]
    fn bad_zip_entries() {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let o = zip::write::SimpleFileOptions::default();
        use std::io::Write;
        z.start_file("good.png", o).unwrap();
        z.write_all(&crate::skin::starter(false, ArmModel::Classic).encode_png()).unwrap();
        z.start_file("bad.png", o).unwrap();
        z.write_all(b"nope").unwrap();
        z.start_file("readme.txt", o).unwrap();
        z.write_all(b"hi").unwrap();
        let bytes = z.finish().unwrap().into_inner();
        let (skins, errors) = read_zip(&bytes).unwrap();
        assert_eq!(skins.len(), 1);
        assert_eq!(skins[0].group, Group::Other);
        assert_eq!(errors.len(), 1);
        assert!(read_zip(b"not a zip").is_err());
    }
}
