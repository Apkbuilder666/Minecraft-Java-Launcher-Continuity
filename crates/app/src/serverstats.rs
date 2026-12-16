//! Live server statistics for the Performance tab: TPS (asked from the
//! server every 15 s with its own command), memory of the server process
//! and players online, sampled every 5 s and kept for 30 minutes.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use mclaunch_server::ServerKind;

pub const SAMPLE_EVERY: Duration = Duration::from_secs(5);
pub const TPS_EVERY: Duration = Duration::from_secs(15);
pub const KEEP: Duration = Duration::from_secs(30 * 60);
/// TPS replies that arrive this long after an automatic poll are kept out
/// of the console.
pub const REPLY_WINDOW: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    pub at: Instant,
    pub value: f64,
}

#[derive(Debug, Default)]
pub struct Series {
    pub points: VecDeque<Sample>,
}

impl Series {
    pub fn push(&mut self, value: f64) {
        let now = Instant::now();
        self.points.push_back(Sample { at: now, value });
        while self.points.front().is_some_and(|p| now.duration_since(p.at) > KEEP) {
            self.points.pop_front();
        }
    }

    pub fn last(&self) -> Option<f64> {
        self.points.back().map(|p| p.value)
    }
}

#[derive(Debug, Default)]
pub struct ServerStats {
    pub tps: Series,
    pub memory_mb: Series,
    pub players: Series,
    /// The command that reports TPS, if this server has one.
    pub tps_command: Option<&'static str>,
    pub last_sample: Option<Instant>,
    pub last_tps_poll: Option<Instant>,
    /// Hide the reply to an automatic poll until then.
    pub awaiting_reply: Option<Instant>,
}

/// `1.20.3` and newer (vanilla `tick query`).
fn has_tick_query(mc: &str) -> bool {
    let parts: Vec<u32> = mc.split(['.', '-']).map_while(|p| p.parse().ok()).collect();
    match parts.as_slice() {
        [1, minor, ..] if *minor > 20 => true,
        [1, 20, patch, ..] => *patch >= 3,
        [major, ..] if *major >= 2 => true,
        _ => false,
    }
}

/// How to ask this server for its TPS.
pub fn tps_command(kind: ServerKind, mc: &str) -> Option<&'static str> {
    match kind {
        ServerKind::Paper | ServerKind::Purpur | ServerKind::Folia | ServerKind::Spigot => Some("tps"),
        ServerKind::Forge => Some("forge tps"),
        ServerKind::NeoForge => Some("neoforge tps"),
        ServerKind::Vanilla | ServerKind::Fabric if has_tick_query(mc) => Some("tick query"),
        _ => None,
    }
}

/// Remove terminal colour codes (`ESC[33m`): Paper colours its console.
pub fn strip_ansi(line: &str) -> String {
    if !line.contains('\u{1b}') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len());
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            if it.peek() == Some(&'[') {
                it.next();
                // parameters, then one final letter
                for d in it.by_ref() {
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// The text after the log prefix, without colour codes.
fn message(line: &str) -> String {
    let line = &strip_ansi(line);
    let m = match line.find("]: ") {
        Some(i) => &line[i + 3..],
        None => line,
    };
    let mut out = String::new();
    let mut it = m.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// TPS from a reply line, if it is one:
/// - Paper/Spigot `TPS from last 1m, 5m, 15m: 20.0, 19.98, 20.0`
/// - Forge/NeoForge `Overall: Mean tick time: 1.23 ms. Mean TPS: 20.000`
/// - vanilla `Average time per tick: 3.4ms (Target: 50.0ms)`
pub fn parse_tps(line: &str) -> Option<f64> {
    let m = message(line);
    let num = |s: &str| -> Option<f64> { s.trim().trim_start_matches('*').trim_end_matches(['.', ',']).parse().ok() };
    if let Some(rest) = m.split("TPS from last 1m, 5m, 15m:").nth(1) {
        return num(rest.split(',').next()?).map(|t| t.min(20.0));
    }
    if m.trim_start().starts_with("Overall") {
        if let Some(rest) = m.split("Mean TPS:").nth(1) {
            return num(rest.split_whitespace().next()?);
        }
    }
    if let Some(rest) = m.split("Average time per tick:").nth(1) {
        let ms = num(rest.trim().split(['m', ' ']).next()?)?;
        let target = rest
            .split("Target:")
            .nth(1)
            .and_then(|t| num(t.trim().split(['m', ' ']).next()?))
            .unwrap_or(50.0);
        return (ms > 0.0).then(|| (1000.0 / ms).min(1000.0 / target));
    }
    None
}

/// Lines of a TPS reply (to keep the console clean after automatic polls).
pub fn is_tps_reply(line: &str) -> bool {
    let m = message(line);
    let m = m.trim();
    parse_tps(line).is_some()
        || m.starts_with("The game is running normally")
        || m.starts_with("The game is frozen")
        || m.starts_with("Target tick rate")
        || m.starts_with("Percentiles:")
        || m.starts_with("Average time per tick")
        || m.contains("Mean tick time:")
        || m.starts_with("TPS from last")
}

impl ServerStats {
    pub fn new(kind: ServerKind, mc: &str) -> Self {
        Self { tps_command: tps_command(kind, mc), ..Default::default() }
    }

    /// A server line: records a TPS reply. Returns false if the line
    /// should not be shown (it answers an automatic poll).
    pub fn on_line(&mut self, line: &str) -> bool {
        let auto = self.awaiting_reply.is_some_and(|t| Instant::now() < t);
        if let Some(t) = parse_tps(line) {
            self.tps.push(t);
        }
        !(auto && is_tps_reply(line))
    }
}

/// Resident memory of a process in MB.
pub fn process_memory_mb(pid: u32) -> Option<f64> {
    if pid == 0 {
        return None;
    }
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let kb: f64 = status
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))?
            .split_whitespace()
            .next()?
            .parse()
            .ok()?;
        Some(kb / 1024.0)
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &pid.to_string()]).output().ok()?;
        let kb: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
        Some(kb / 1024.0)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        // "java.exe","1234","Console","1","1,234,567 K"
        let text = String::from_utf8_lossy(&out.stdout);
        let field = text.lines().next()?.rsplit("\",\"").next()?;
        let digits: String = field.chars().filter(|c| c.is_ascii_digit()).collect();
        let kb: f64 = digits.parse().ok()?;
        Some(kb / 1024.0)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tps_lines() {
        assert_eq!(parse_tps("[12:00:00 INFO]: §6TPS from last 1m, 5m, 15m: §a20.0, §a19.98, §a20.0"), Some(20.0));
        assert_eq!(parse_tps("[12:00:00 INFO]: TPS from last 1m, 5m, 15m: *20.0, 18.5, 17.2"), Some(20.0));
        assert_eq!(parse_tps("[12:00:00 INFO]: TPS from last 1m, 5m, 15m: 14.71, 18.5, 17.2"), Some(14.71));
        assert_eq!(parse_tps("[Server thread/INFO]: Overall: Mean tick time: 1.234 ms. Mean TPS: 20.000"), Some(20.0));
        assert_eq!(parse_tps("[Server thread/INFO]: Average time per tick: 4.0ms (Target: 50.0ms)"), Some(20.0));
        let slow = parse_tps("[Server thread/INFO]: Average time per tick: 80.0ms (Target: 50.0ms)").unwrap();
        assert!((slow - 12.5).abs() < 1e-9);
        assert_eq!(parse_tps("[Server thread/INFO]: Done (3.2s)! For help, type \"help\""), None);
        assert!(is_tps_reply("[Server thread/INFO]: Target tick rate: 20.0 per second."));
        assert!(!is_tps_reply("[Server thread/INFO]: Steve joined the game"));
        // Paper's real reply, with terminal colours
        let paper = "[17:15:41 INFO]: \u{1b}[33mTPS from last 1m, 5m, 15m: \u{1b}[0m\u{1b}[92m20.0\u{1b}[0m, \u{1b}[92m19.5\u{1b}[0m, \u{1b}[92m20.0\u{1b}[0m";
        assert_eq!(parse_tps(paper), Some(20.0));
        assert_eq!(strip_ansi(paper), "[17:15:41 INFO]: TPS from last 1m, 5m, 15m: 20.0, 19.5, 20.0");
    }

    #[test]
    fn commands_by_server() {
        assert_eq!(tps_command(ServerKind::Paper, "1.21.1"), Some("tps"));
        assert_eq!(tps_command(ServerKind::NeoForge, "1.21.1"), Some("neoforge tps"));
        assert_eq!(tps_command(ServerKind::Vanilla, "1.21.1"), Some("tick query"));
        assert_eq!(tps_command(ServerKind::Vanilla, "1.20.3"), Some("tick query"));
        assert_eq!(tps_command(ServerKind::Vanilla, "1.20.1"), None);
        assert_eq!(tps_command(ServerKind::Fabric, "26.1"), Some("tick query"));
    }

    #[test]
    fn auto_poll_replies_are_hidden() {
        let mut s = ServerStats::new(ServerKind::Paper, "1.21.1");
        let line = "[INFO]: TPS from last 1m, 5m, 15m: 19.5, 19.9, 20.0";
        assert!(s.on_line(line), "asked by hand: shown");
        s.awaiting_reply = Some(Instant::now() + Duration::from_secs(4));
        assert!(!s.on_line(line), "automatic poll: hidden");
        assert!(s.on_line("[INFO]: Steve joined the game"));
        assert_eq!(s.tps.points.len(), 2);
        assert_eq!(s.tps.last(), Some(19.5));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn memory_of_this_process() {
        let mb = process_memory_mb(std::process::id()).unwrap();
        assert!(mb > 1.0, "{mb}");
        assert!(process_memory_mb(0).is_none());
    }
}
