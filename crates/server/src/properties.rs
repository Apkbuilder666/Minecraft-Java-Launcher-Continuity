//! `server.properties` editing that keeps comments and key order.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerProperties {
    lines: Vec<String>,
}

/// Defaults for a new local server. `online-mode=false` because offline
/// profiles cannot authenticate; the UI warns that this is for LAN/private
/// use only.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("motd", "A mclaunch server"),
    ("server-port", "25565"),
    ("online-mode", "false"),
    ("max-players", "10"),
    ("gamemode", "survival"),
    ("difficulty", "normal"),
    ("pvp", "true"),
    ("white-list", "false"),
    ("view-distance", "10"),
    ("spawn-protection", "16"),
    ("allow-flight", "false"),
    ("enable-command-block", "false"),
    ("level-name", "world"),
    ("level-seed", ""),
];

impl ServerProperties {
    pub fn parse(text: &str) -> Self {
        Self {
            lines: text.lines().map(str::to_string).collect(),
        }
    }

    pub fn with_defaults() -> Self {
        let mut p = Self::parse("#Minecraft server properties\n#Created by mclaunch\n");
        for (k, v) in DEFAULTS {
            p.set(k, v);
        }
        p
    }

    fn key_of(line: &str) -> Option<&str> {
        let t = line.trim_start();
        if t.starts_with('#') || t.starts_with('!') {
            return None;
        }
        t.split_once('=').map(|(k, _)| k.trim())
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines.iter().find_map(|l| {
            (Self::key_of(l) == Some(key)).then(|| l.split_once('=').map(|(_, v)| v).unwrap_or(""))
        })
    }

    pub fn set(&mut self, key: &str, value: &str) {
        let value = value.replace(['\n', '\r'], " ");
        let line = format!("{key}={value}");
        match self.lines.iter_mut().find(|l| Self::key_of(l) == Some(key)) {
            Some(l) => *l = line,
            None => self.lines.push(line),
        }
    }

    /// A value with Java properties escapes decoded (`\u00A7` -> `§`,
    /// `\n` -> a line break, `\\` -> `\`).
    pub fn get_text(&self, key: &str) -> Option<String> {
        self.get(key).map(unescape)
    }

    /// Store text the way Java reads it: non-ASCII as `\uXXXX`, line
    /// breaks as `\n` (the MOTD's second line).
    pub fn set_text(&mut self, key: &str, value: &str) {
        let line = format!("{key}={}", escape(value));
        match self.lines.iter_mut().find(|l| Self::key_of(l) == Some(key)) {
            Some(l) => *l = line,
            None => self.lines.push(line),
        }
    }

    pub fn port(&self) -> u16 {
        self.get("server-port")
            .and_then(|p| p.trim().parse().ok())
            .unwrap_or(25565)
    }

    pub fn online_mode(&self) -> bool {
        self.get("online-mode")
            .map(|v| v.trim() == "true")
            .unwrap_or(true)
    }

    pub fn to_text(&self) -> String {
        let mut s = self.lines.join("\n");
        s.push('\n');
        s
    }
}

/// Decode Java properties escapes in a value.
pub fn unescape(v: &str) -> String {
    let mut out = String::new();
    let mut it = v.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => {}
            Some('u') => {
                let hex: String = (0..4).filter_map(|_| it.next()).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(ch) => out.push(ch),
                    None => {
                        out.push_str("\\u");
                        out.push_str(&hex);
                    }
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// Encode a value for `server.properties` (ASCII only, so every server
/// version reads it the same).
pub fn escape(v: &str) -> String {
    let mut out = String::new();
    for c in v.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04X}"));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_escapes() {
        let mut p = ServerProperties::parse("motd=\\u00A7aHello\\nWorld\n");
        assert_eq!(p.get_text("motd").unwrap(), "§aHello\nWorld");
        p.set_text("motd", "§6Gold §lBold\nLine 2 é");
        assert_eq!(p.get("motd").unwrap(), "\\u00A76Gold \\u00A7lBold\\nLine 2 \\u00E9");
        assert_eq!(p.get_text("motd").unwrap(), "§6Gold §lBold\nLine 2 é");
    }

    #[test]
    fn roundtrip_keeps_comments_and_order() {
        let text = "#Minecraft server properties\n#Mon Oct 13\nmotd=Hello\nserver-port=25570\nonline-mode=true\n";
        let mut p = ServerProperties::parse(text);
        assert_eq!(p.get("motd"), Some("Hello"));
        assert_eq!(p.port(), 25570);
        assert!(p.online_mode());
        p.set("online-mode", "false");
        p.set("max-players", "4");
        assert_eq!(
            p.to_text(),
            "#Minecraft server properties\n#Mon Oct 13\nmotd=Hello\nserver-port=25570\nonline-mode=false\nmax-players=4\n"
        );
    }

    #[test]
    fn defaults_are_offline() {
        let p = ServerProperties::with_defaults();
        assert!(!p.online_mode());
        assert_eq!(p.port(), 25565);
        let mut p = p;
        p.set("motd", "line\nbreak");
        assert_eq!(p.get("motd"), Some("line break"));
    }
}
