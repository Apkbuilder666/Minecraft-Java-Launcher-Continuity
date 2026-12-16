//! `options.txt` of an instance: video settings, key bindings and the
//! resource pack list. Every line that isn't changed is kept as it was.

use eframe::egui;

/// The lines of an `options.txt`, in order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptionsFile {
    lines: Vec<String>,
}

impl OptionsFile {
    pub fn parse(text: &str) -> Self {
        Self { lines: text.lines().map(str::to_string).collect() }
    }

    pub fn to_text(&self) -> String {
        let mut s = self.lines.join("\n");
        s.push('\n');
        s
    }

    fn key_of(line: &str) -> Option<&str> {
        line.split_once(':').map(|(k, _)| k)
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.lines.iter().find_map(|l| (Self::key_of(l) == Some(key)).then(|| l.split_once(':').map(|(_, v)| v).unwrap_or("")))
    }

    pub fn set(&mut self, key: &str, value: &str) {
        let line = format!("{key}:{value}");
        match self.lines.iter_mut().find(|l| Self::key_of(l) == Some(key)) {
            Some(l) => *l = line,
            None => self.lines.push(line),
        }
    }

    /// `key_key.forward` entries: `(binding id, value)`, in file order.
    pub fn key_bindings(&self) -> Vec<(String, String)> {
        self.lines
            .iter()
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                Some((k.strip_prefix("key_")?.to_string(), v.to_string()))
            })
            .collect()
    }

    // ---------------------------------------------------------- packs

    /// `resourcePacks:[…]` as stored: lowest priority first.
    pub fn resource_packs(&self) -> Vec<String> {
        self.get("resourcePacks")
            .and_then(|v| serde_json::from_str::<Vec<String>>(v.trim()).ok())
            .unwrap_or_default()
    }

    /// Store the pack list (lowest priority first). Packs turned on are also
    /// taken out of `incompatibleResourcePacks`, so the game doesn't ask.
    pub fn set_resource_packs(&mut self, list: &[String]) {
        self.set("resourcePacks", &serde_json::to_string(list).unwrap_or_else(|_| "[]".into()));
        if let Some(v) = self.get("incompatibleResourcePacks") {
            let mut inc: Vec<String> = serde_json::from_str(v.trim()).unwrap_or_default();
            inc.retain(|e| !list.contains(e));
            self.set("incompatibleResourcePacks", &serde_json::to_string(&inc).unwrap_or_else(|_| "[]".into()));
        }
    }
}

// ---------------------------------------------------------------- FOV

/// Field of view in degrees. Before 1.19 the file stores `(fov - 70) / 40`
/// (`0.0` = 70°), from 1.19 on whole degrees.
pub fn fov_degrees(stored: &str) -> Option<f32> {
    let v: f32 = stored.trim().parse().ok()?;
    Some(if stored.contains('.') && (-1.0..=1.0).contains(&v) { 70.0 + v * 40.0 } else { v })
}

/// Store degrees the same way the file already does.
pub fn fov_stored(stored_before: &str, degrees: f32) -> String {
    let d = degrees.round().clamp(30.0, 110.0);
    if stored_before.contains('.') {
        format!("{}", (d - 70.0) / 40.0)
    } else {
        format!("{}", d as i32)
    }
}

// ----------------------------------------------------------- key names

/// `(egui key, 1.13+ name, LWJGL 2 code used before 1.13, label)`.
const KEYS: &[(egui::Key, &str, i32, &str)] = {
    use egui::Key::*;
    &[
        (A, "a", 30, "A"), (B, "b", 48, "B"), (C, "c", 46, "C"), (D, "d", 32, "D"), (E, "e", 18, "E"),
        (F, "f", 33, "F"), (G, "g", 34, "G"), (H, "h", 35, "H"), (I, "i", 23, "I"), (J, "j", 36, "J"),
        (K, "k", 37, "K"), (L, "l", 38, "L"), (M, "m", 50, "M"), (N, "n", 49, "N"), (O, "o", 24, "O"),
        (P, "p", 25, "P"), (Q, "q", 16, "Q"), (R, "r", 19, "R"), (S, "s", 31, "S"), (T, "t", 20, "T"),
        (U, "u", 22, "U"), (V, "v", 47, "V"), (W, "w", 17, "W"), (X, "x", 45, "X"), (Y, "y", 21, "Y"),
        (Z, "z", 44, "Z"),
        (Num0, "0", 11, "0"), (Num1, "1", 2, "1"), (Num2, "2", 3, "2"), (Num3, "3", 4, "3"), (Num4, "4", 5, "4"),
        (Num5, "5", 6, "5"), (Num6, "6", 7, "6"), (Num7, "7", 8, "7"), (Num8, "8", 9, "8"), (Num9, "9", 10, "9"),
        (F1, "f1", 59, "F1"), (F2, "f2", 60, "F2"), (F3, "f3", 61, "F3"), (F4, "f4", 62, "F4"), (F5, "f5", 63, "F5"),
        (F6, "f6", 64, "F6"), (F7, "f7", 65, "F7"), (F8, "f8", 66, "F8"), (F9, "f9", 67, "F9"), (F10, "f10", 68, "F10"),
        (F11, "f11", 87, "F11"), (F12, "f12", 88, "F12"),
        (Space, "space", 57, "Space"), (Enter, "enter", 28, "Enter"), (Escape, "escape", 1, "Esc"), (Tab, "tab", 15, "Tab"),
        (Backspace, "backspace", 14, "Backspace"), (Insert, "insert", 210, "Insert"), (Delete, "delete", 211, "Delete"),
        (Home, "home", 199, "Home"), (End, "end", 207, "End"), (PageUp, "page.up", 201, "Page Up"),
        (PageDown, "page.down", 209, "Page Down"), (ArrowUp, "up", 200, "↑"), (ArrowDown, "down", 208, "↓"),
        (ArrowLeft, "left", 203, "←"), (ArrowRight, "right", 205, "→"),
        (Minus, "minus", 12, "-"), (Equals, "equal", 13, "="), (OpenBracket, "left.bracket", 26, "["),
        (CloseBracket, "right.bracket", 27, "]"), (Semicolon, "semicolon", 39, ";"), (Quote, "apostrophe", 40, "'"),
        (Comma, "comma", 51, ","), (Period, "period", 52, "."), (Slash, "slash", 53, "/"),
        (Backslash, "backslash", 43, "\\"), (Backtick, "grave.accent", 41, "`"),
    ]
};

/// Modifier keys (`1.13+ name`, LWJGL 2 code, label); egui reports them as
/// modifiers, not keys.
pub const MODIFIERS: [(&str, i32, &str); 3] = [
    ("left.shift", 42, "Left Shift"),
    ("left.control", 29, "Left Ctrl"),
    ("left.alt", 56, "Left Alt"),
];

const MOUSE: [(egui::PointerButton, &str, i32, &str); 5] = [
    (egui::PointerButton::Primary, "left", -100, "Left Button"),
    (egui::PointerButton::Secondary, "right", -99, "Right Button"),
    (egui::PointerButton::Middle, "middle", -98, "Middle Button"),
    (egui::PointerButton::Extra1, "4", -97, "Mouse Button 4"),
    (egui::PointerButton::Extra2, "5", -96, "Mouse Button 5"),
];

/// Do the bindings use 1.13+ names (`key.keyboard.w`)?
pub fn modern_keys(bindings: &[(String, String)]) -> bool {
    bindings.iter().any(|(_, v)| v.starts_with("key."))
}

/// The stored value for a key, a modifier or a mouse button.
pub enum Input {
    Key(egui::Key),
    Modifier(usize),
    Mouse(egui::PointerButton),
}

pub fn stored_value(input: &Input, modern: bool) -> Option<String> {
    Some(match input {
        Input::Key(k) => {
            let (_, name, code, _) = KEYS.iter().find(|e| e.0 == *k)?;
            if modern { format!("key.keyboard.{name}") } else { code.to_string() }
        }
        Input::Modifier(i) => {
            let (name, code, _) = MODIFIERS.get(*i)?;
            if modern { format!("key.keyboard.{name}") } else { code.to_string() }
        }
        Input::Mouse(b) => {
            let (_, name, code, _) = MOUSE.iter().find(|e| e.0 == *b)?;
            if modern { format!("key.mouse.{name}") } else { code.to_string() }
        }
    })
}

/// "Left Shift", "W", "Right Button" for a stored value (either format).
pub fn value_label(v: &str) -> String {
    if v == "key.keyboard.unknown" || v == "0" {
        return "Not bound".into();
    }
    if let Some(n) = v.strip_prefix("key.keyboard.") {
        if let Some(k) = KEYS.iter().find(|e| e.1 == n) {
            return k.3.to_string();
        }
        if let Some(m) = MODIFIERS.iter().find(|e| e.0 == n) {
            return m.2.to_string();
        }
        let n = n.replace('.', " ");
        let mut c = n.chars();
        return c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default();
    }
    if let Some(n) = v.strip_prefix("key.mouse.") {
        return MOUSE.iter().find(|e| e.1 == n).map(|e| e.3.to_string()).unwrap_or_else(|| format!("Mouse {n}"));
    }
    if let Ok(code) = v.trim().parse::<i32>() {
        if let Some(k) = KEYS.iter().find(|e| e.2 == code) {
            return k.3.to_string();
        }
        if let Some(m) = MODIFIERS.iter().find(|e| e.1 == code) {
            return m.2.to_string();
        }
        if let Some(m) = MOUSE.iter().find(|e| e.2 == code) {
            return m.3.to_string();
        }
        return format!("Key {code}");
    }
    v.to_string()
}

/// A readable name for a binding id (`key.forward` → "Walk forwards").
pub fn binding_label(id: &str) -> String {
    let known = [
        ("key.forward", "Walk forwards"),
        ("key.back", "Walk backwards"),
        ("key.left", "Strafe left"),
        ("key.right", "Strafe right"),
        ("key.jump", "Jump"),
        ("key.sneak", "Sneak"),
        ("key.sprint", "Sprint"),
        ("key.inventory", "Inventory"),
        ("key.swapOffhand", "Swap item with offhand"),
        ("key.drop", "Drop selected item"),
        ("key.use", "Use item / place block"),
        ("key.attack", "Attack / destroy"),
        ("key.pickItem", "Pick block"),
        ("key.chat", "Open chat"),
        ("key.playerlist", "List players"),
        ("key.command", "Open command"),
        ("key.socialInteractions", "Social interactions"),
        ("key.screenshot", "Take screenshot"),
        ("key.togglePerspective", "Toggle perspective"),
        ("key.smoothCamera", "Cinematic camera"),
        ("key.fullscreen", "Toggle fullscreen"),
        ("key.spectatorOutlines", "Highlight players (spectators)"),
        ("key.advancements", "Advancements"),
        ("key.saveToolbarActivator", "Save hotbar"),
        ("key.loadToolbarActivator", "Load hotbar"),
        ("key.fog", "Toggle fog"),
    ];
    if let Some((_, l)) = known.iter().find(|(k, _)| *k == id) {
        return l.to_string();
    }
    if let Some(n) = id.strip_prefix("key.hotbar.") {
        return format!("Hotbar slot {n}");
    }
    // key.modid.someAction / key.categories… → "Some action"
    let last = id.rsplit('.').next().unwrap_or(id);
    let mut out = String::new();
    for (i, c) in last.chars().enumerate() {
        if i > 0 && c.is_uppercase() {
            out.push(' ');
        }
        out.push(if i == 0 { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() });
    }
    out.replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTS: &str = "version:3955\nfov:0.25\nrenderDistance:12\nguiScale:0\nresourcePacks:[\"vanilla\",\"file/A.zip\"]\nincompatibleResourcePacks:[\"file/B.zip\"]\nkey_key.forward:key.keyboard.w\nkey_key.sneak:key.keyboard.left.shift\nkey_key.attack:key.mouse.left\nsoundCategory_master:1.0\n";

    #[test]
    fn read_and_write_keep_other_lines() {
        let mut o = OptionsFile::parse(OPTS);
        assert_eq!(o.get("renderDistance"), Some("12"));
        o.set("renderDistance", "16");
        o.set("newKey", "x");
        let t = o.to_text();
        assert!(t.contains("renderDistance:16\n"));
        assert!(t.contains("soundCategory_master:1.0\n"));
        assert!(t.ends_with("newKey:x\n"));
        assert_eq!(t.lines().count(), OPTS.lines().count() + 1);
    }

    #[test]
    fn fov_both_formats() {
        assert_eq!(fov_degrees("0.0"), Some(70.0));
        assert_eq!(fov_degrees("0.25"), Some(80.0));
        assert_eq!(fov_degrees("-1.0"), Some(30.0));
        assert_eq!(fov_degrees("90"), Some(90.0));
        assert_eq!(fov_stored("0.25", 90.0), "0.5");
        assert_eq!(fov_stored("70", 95.4), "95");
    }

    #[test]
    fn packs() {
        let mut o = OptionsFile::parse(OPTS);
        assert_eq!(o.resource_packs(), ["vanilla", "file/A.zip"]);
        o.set_resource_packs(&["vanilla".into(), "file/B.zip".into(), "file/A.zip".into()]);
        assert_eq!(o.resource_packs(), ["vanilla", "file/B.zip", "file/A.zip"]);
        assert_eq!(o.get("incompatibleResourcePacks"), Some("[]"), "turned on: not incompatible any more");
    }

    #[test]
    fn key_names() {
        let o = OptionsFile::parse(OPTS);
        let b = o.key_bindings();
        assert_eq!(b.len(), 3);
        assert!(modern_keys(&b));
        assert_eq!(value_label("key.keyboard.w"), "W");
        assert_eq!(value_label("key.keyboard.left.shift"), "Left Shift");
        assert_eq!(value_label("key.mouse.left"), "Left Button");
        assert_eq!(value_label("17"), "W");
        assert_eq!(value_label("-99"), "Right Button");
        assert_eq!(value_label("key.keyboard.unknown"), "Not bound");
        assert_eq!(stored_value(&Input::Key(egui::Key::G), true).unwrap(), "key.keyboard.g");
        assert_eq!(stored_value(&Input::Key(egui::Key::G), false).unwrap(), "34");
        assert_eq!(stored_value(&Input::Modifier(1), false).unwrap(), "29");
        assert_eq!(stored_value(&Input::Mouse(egui::PointerButton::Middle), true).unwrap(), "key.mouse.middle");
        assert_eq!(binding_label("key.forward"), "Walk forwards");
        assert_eq!(binding_label("key.hotbar.3"), "Hotbar slot 3");
        assert_eq!(binding_label("key.journeymap.fullscreenMap"), "Fullscreen map");
    }
}
