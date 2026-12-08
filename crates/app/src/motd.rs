//! Minecraft formatting codes (`§a`, `§l`, …) for the server MOTD editor:
//! parse them into styled spans and draw them the way the multiplayer
//! screen does.

use eframe::egui::{self, text::LayoutJob, Color32, FontId, Stroke, TextFormat};

/// `(code, name, colour)` of the 16 colours.
pub const COLORS: [(char, &str, Color32); 16] = [
    ('0', "Black", Color32::from_rgb(0x00, 0x00, 0x00)),
    ('1', "Dark blue", Color32::from_rgb(0x00, 0x00, 0xAA)),
    ('2', "Dark green", Color32::from_rgb(0x00, 0xAA, 0x00)),
    ('3', "Dark aqua", Color32::from_rgb(0x00, 0xAA, 0xAA)),
    ('4', "Dark red", Color32::from_rgb(0xAA, 0x00, 0x00)),
    ('5', "Dark purple", Color32::from_rgb(0xAA, 0x00, 0xAA)),
    ('6', "Gold", Color32::from_rgb(0xFF, 0xAA, 0x00)),
    ('7', "Gray", Color32::from_rgb(0xAA, 0xAA, 0xAA)),
    ('8', "Dark gray", Color32::from_rgb(0x55, 0x55, 0x55)),
    ('9', "Blue", Color32::from_rgb(0x55, 0x55, 0xFF)),
    ('a', "Green", Color32::from_rgb(0x55, 0xFF, 0x55)),
    ('b', "Aqua", Color32::from_rgb(0x55, 0xFF, 0xFF)),
    ('c', "Red", Color32::from_rgb(0xFF, 0x55, 0x55)),
    ('d', "Light purple", Color32::from_rgb(0xFF, 0x55, 0xFF)),
    ('e', "Yellow", Color32::from_rgb(0xFF, 0xFF, 0x55)),
    ('f', "White", Color32::from_rgb(0xFF, 0xFF, 0xFF)),
];

/// `(code, label, tooltip)` of the style codes.
pub const STYLES: [(char, &str, &str); 6] = [
    ('l', "B", "Bold"),
    ('o', "I", "Italic"),
    ('n', "U", "Underline"),
    ('m', "S", "Strikethrough"),
    ('k', "?", "Obfuscated (random characters)"),
    ('r', "Reset", "Back to plain gray text"),
];

/// The MOTD's default colour (gray).
pub const DEFAULT: Color32 = Color32::from_rgb(0xAA, 0xAA, 0xAA);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub color: Color32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub obfuscated: bool,
}

pub fn color_of(code: char) -> Option<Color32> {
    COLORS.iter().find(|c| c.0 == code.to_ascii_lowercase()).map(|c| c.2)
}

/// Split text with `§` codes into styled spans. A colour code resets the
/// styles, as in game.
pub fn parse(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut cur = Span {
        text: String::new(),
        color: DEFAULT,
        bold: false,
        italic: false,
        underline: false,
        strike: false,
        obfuscated: false,
    };
    let mut it = text.chars();
    while let Some(c) = it.next() {
        if c != '§' {
            cur.text.push(c);
            continue;
        }
        let Some(code) = it.next() else { break };
        if !cur.text.is_empty() {
            out.push(cur.clone());
            cur.text.clear();
        }
        let code = code.to_ascii_lowercase();
        if let Some(col) = color_of(code) {
            cur = Span { text: String::new(), color: col, bold: false, italic: false, underline: false, strike: false, obfuscated: false };
            continue;
        }
        match code {
            'l' => cur.bold = true,
            'o' => cur.italic = true,
            'n' => cur.underline = true,
            'm' => cur.strike = true,
            'k' => cur.obfuscated = true,
            'r' => cur = Span { text: String::new(), color: DEFAULT, bold: false, italic: false, underline: false, strike: false, obfuscated: false },
            _ => {}
        }
    }
    if !cur.text.is_empty() {
        out.push(cur);
    }
    out
}

/// The text without codes (to count visible characters).
pub fn plain(text: &str) -> String {
    parse(text).into_iter().map(|s| s.text).collect()
}

/// Build an egui layout for the spans. `tick` animates obfuscated text.
pub fn layout(spans: &[Span], font: FontId, tick: u64) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (i, s) in spans.iter().enumerate() {
        let text = if s.obfuscated {
            s.text
                .chars()
                .enumerate()
                .map(|(j, c)| {
                    if c.is_whitespace() {
                        c
                    } else {
                        let k = (tick as usize).wrapping_mul(31).wrapping_add(i * 7 + j * 13) % 26;
                        (b'a' + k as u8) as char
                    }
                })
                .collect()
        } else {
            s.text.clone()
        };
        let mut fmt = TextFormat {
            font_id: font.clone(),
            color: s.color,
            italics: s.italic,
            ..Default::default()
        };
        if s.underline {
            fmt.underline = Stroke::new(1.0_f32, s.color);
        }
        if s.strike {
            fmt.strikethrough = Stroke::new(1.0_f32, s.color);
        }
        // egui has no bold toggle for one font: a slightly brighter colour
        // and a heavier underline-free look is the closest.
        if s.bold {
            fmt.color = brighten(s.color);
            fmt.font_id.size += 0.6;
        }
        job.append(&text, 0.0, fmt);
    }
    job
}

fn brighten(c: Color32) -> Color32 {
    let f = |v: u8| (v as u16 + (255 - v as u16) / 5) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// Draw the MOTD (up to two lines) at the cursor.
pub fn label(ui: &mut egui::Ui, text: &str, size: f32) {
    let tick = (ui.input(|i| i.time) * 12.0) as u64;
    if text.contains("§k") || text.contains("§K") {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(80));
    }
    for line in text.split('\n').take(2) {
        let job = layout(&parse(line), FontId::monospace(size), tick);
        ui.label(job);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_codes() {
        let s = parse("§aHello §lWorld§r!");
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].text, "Hello ");
        assert_eq!(s[0].color, color_of('a').unwrap());
        assert!(s[1].bold && s[1].color == color_of('a').unwrap());
        assert_eq!(s[2].color, DEFAULT);
        assert!(!s[2].bold);
        // a colour resets the styles
        let s = parse("§l§6gold");
        assert!(!s[0].bold);
        assert_eq!(plain("§6A§lB§r C"), "AB C");
        assert_eq!(plain("trailing §"), "trailing ");
    }
}
