//! `config.toml` — launcher-wide settings.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

/// A saved multiplayer server for the quick-join dropdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedServer {
    pub name: String,
    /// `host` or `host:port`.
    pub address: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Offline usernames the user has created.
    pub accounts: Vec<String>,
    /// Index into `accounts` of the active one.
    pub active_account: usize,
    pub theme: Theme,
    /// Accent colour as `#RRGGBB`.
    pub accent: String,
    /// Parallel downloads.
    pub download_threads: usize,
    /// Never touch the network when set.
    pub offline_mode: bool,
    /// Default max heap for new instances, in MiB.
    pub default_ram_mb: u32,
    pub language: String,
    /// Also detect Java from `JAVA_HOME`/`PATH` in addition to `java/*.zip`.
    pub use_system_java: bool,
    /// Download the Temurin Java a version needs when it is missing at launch.
    pub auto_install_java: bool,
    /// Skin (from `skins/`) to play with; empty = the game's default skin.
    pub play_skin: String,
    /// Cape (from `capes/`) whose design the elytra wears in game; empty =
    /// the normal elytra.
    pub play_cape: String,
    pub selected_instance: Option<String>,
    /// Most recently played first.
    pub recent_instances: Vec<String>,
    pub servers: Vec<SavedServer>,
    /// Hide the launcher window while the game runs.
    pub minimize_on_launch: bool,
    /// UI scale factor.
    pub ui_scale: f32,
    /// Optional CurseForge API key (console.curseforge.com). Enables SHA-1
    /// checks and respects authors' third-party download settings.
    pub curseforge_api_key: String,
    /// Look for mod problems (missing dependencies, duplicates, wrong
    /// loader or Minecraft version) before starting a modded instance.
    pub check_mods_before_launch: bool,
    /// Back up the worlds of an instance (those changed since their last
    /// backup) before the game starts.
    pub backup_worlds_on_launch: bool,
    /// Automatic world backups kept per world (manual ones are never
    /// removed).
    pub world_backups_keep: u32,
    /// Ask GitHub at startup whether a newer launcher release exists. Only
    /// asks: nothing is downloaded unless the user says so.
    pub check_launcher_updates: bool,
    /// A release the user chose to skip (`1.1.9`): not offered again.
    pub skipped_launcher_version: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            accounts: Vec::new(),
            active_account: 0,
            theme: Theme::Dark,
            accent: "#5DBB63".to_string(),
            download_threads: 16,
            offline_mode: false,
            default_ram_mb: 4096,
            language: "en".to_string(),
            use_system_java: true,
            auto_install_java: true,
            play_skin: String::new(),
            play_cape: String::new(),
            selected_instance: None,
            recent_instances: Vec::new(),
            servers: Vec::new(),
            minimize_on_launch: false,
            ui_scale: 1.0,
            curseforge_api_key: String::new(),
            check_mods_before_launch: true,
            backup_worlds_on_launch: true,
            world_backups_keep: 5,
            check_launcher_updates: true,
            skipped_launcher_version: String::new(),
        }
    }
}

impl Config {
    /// Load the config, falling back to defaults when missing. A corrupt file
    /// is reported as an error so the caller can decide (the app keeps the
    /// broken file and starts with defaults).
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str::<Config>(&text)
                .map(Config::sanitized)
                .map_err(|e| CoreError::Toml {
                    path: path.to_path_buf(),
                    message: e.to_string(),
                }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(crate::io_err(path)(e)),
        }
    }

    /// Persist atomically through the `SafePath` guard.
    pub fn save(&self, safe: &mclaunch_safety::SafePath, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| CoreError::Toml {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        safe.write(path, text.as_bytes())?;
        Ok(())
    }

    /// Clamp values that would break the launcher.
    pub fn sanitized(mut self) -> Self {
        self.download_threads = self.download_threads.clamp(1, 64);
        self.default_ram_mb = self.default_ram_mb.clamp(512, 65536);
        if !(0.5..=3.0).contains(&self.ui_scale) {
            self.ui_scale = 1.0;
        }
        self.accounts
            .retain(|a| crate::offline::validate_username(a).is_ok());
        if self.active_account >= self.accounts.len() {
            self.active_account = 0;
        }
        if parse_hex_color(&self.accent).is_none() {
            self.accent = Config::default().accent;
        }
        self.curseforge_api_key = clean_api_key(&self.curseforge_api_key);
        self
    }

    /// The CurseForge API key as it should be sent, or `None`.
    pub fn curseforge_key(&self) -> Option<String> {
        Some(clean_api_key(&self.curseforge_api_key)).filter(|k| !k.is_empty())
    }

    pub fn active_username(&self) -> Option<&str> {
        self.accounts.get(self.active_account).map(String::as_str)
    }

    /// Move `name` to the front of the recent list.
    pub fn touch_recent(&mut self, name: &str) {
        self.recent_instances.retain(|n| n != name);
        self.recent_instances.insert(0, name.to_string());
        self.recent_instances.truncate(8);
    }
}

/// Parse `#RRGGBB` into bytes.
/// Clean a pasted API key: drop invisible and whitespace characters (zero
/// width spaces, non-breaking spaces, line breaks), surrounding quotes and
/// a pasted `x-api-key:` header prefix. Keys are printable ASCII.
pub fn clean_api_key(raw: &str) -> String {
    let mut s = raw.trim();
    for prefix in ["x-api-key:", "X-Api-Key:", "x-api-key=", "X-API-KEY:"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest;
        }
    }
    s.chars()
        .filter(|c| c.is_ascii_graphic())
        .collect::<String>()
        .trim_matches(['"', '\'', '`'])
        .to_string()
}

pub fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_keys_are_cleaned() {
        let k = "$2a$10$abcDEF./xyz";
        assert_eq!(clean_api_key(k), k);
        assert_eq!(clean_api_key(&format!("  {k}\r\n")), k);
        assert_eq!(clean_api_key(&format!("\u{200b}{k}\u{a0}")), k);
        assert_eq!(clean_api_key(&format!("'{k}'")), k);
        assert_eq!(clean_api_key(&format!("x-api-key: {k}")), k);
        assert_eq!(clean_api_key("   "), "");
    }

    #[test]
    fn roundtrip_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let safe = mclaunch_safety::SafePath::new(dir.path()).unwrap();
        let path = safe.root().join("config.toml");
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg, Config::default());
        let mut cfg = cfg;
        cfg.accounts.push("Venkat".into());
        cfg.download_threads = 8;
        cfg.save(&safe, &path).unwrap();
        let back = Config::load(&path).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn partial_file_uses_defaults_and_sanitizes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "download_threads = 999\naccounts = ['ok_name', 'bad name!']\naccent='nope'\n",
        )
        .unwrap();
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.download_threads, 64);
        assert_eq!(cfg.accounts, vec!["ok_name".to_string()]);
        assert_eq!(cfg.accent, "#5DBB63");
        assert!(!cfg.offline_mode);
    }

    #[test]
    fn hex() {
        assert_eq!(parse_hex_color("#5DBB63"), Some([0x5d, 0xbb, 0x63]));
        assert_eq!(parse_hex_color("5DBB63"), None);
    }

    #[test]
    fn recent() {
        let mut c = Config::default();
        c.touch_recent("a");
        c.touch_recent("b");
        c.touch_recent("a");
        assert_eq!(c.recent_instances, vec!["a", "b"]);
    }
}
