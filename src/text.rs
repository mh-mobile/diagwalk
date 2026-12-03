//! Character widths, colors, cleaning up strings an AI wrote. The screen's language (Japanese or English).

use unicode_width::UnicodeWidthChar;

/// The first in Japanese, the second otherwise. `tr!("日本語", "English")`
#[macro_export]
macro_rules! tr {
    ($ja:expr, $en:expr) => {
        if $crate::text::ja() { $ja } else { $en }
    };
}

/// Japanese when the first non-empty of LC_ALL, LC_MESSAGES and LANG starts with "ja". When all are empty,
/// `system` (the OS language, e.g. macOS's AppleLocale) decides; terminals started from the Dock often set none.
pub fn japanese(lc_all: Option<&str>, lc_messages: Option<&str>, lang: Option<&str>, system: impl FnOnce() -> Option<String>) -> bool {
    match [lc_all, lc_messages, lang].into_iter().flatten().find(|s| !s.is_empty()) {
        Some(s) => s.starts_with("ja"),
        None => system().is_some_and(|s| s.starts_with("ja")),
    }
}

/// macOS's language setting, e.g. "ja_JP".
#[cfg(not(test))]
fn system_locale() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = std::process::Command::new("defaults").args(["read", "-g", "AppleLocale"]).stderr(std::process::Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Whether the screen is in Japanese. Checked only once.
#[cfg(not(test))]
pub fn ja() -> bool {
    static JA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *JA.get_or_init(|| {
        let var = |k: &str| std::env::var(k).ok();
        japanese(var("LC_ALL").as_deref(), var("LC_MESSAGES").as_deref(), var("LANG").as_deref(), system_locale)
    })
}

/// Tests are in Japanese, whatever the terminal's settings.
#[cfg(test)]
pub fn ja() -> bool {
    true
}

pub type Rgb = (u8, u8, u8);
pub const BG: Rgb = (13, 19, 33);
pub const DARK: Rgb = (8, 12, 21);
pub const LINE: Rgb = (125, 145, 175);
pub const TEXT: Rgb = (236, 242, 250);
pub const MUTE: Rgb = (135, 150, 175);
pub const MARK: Rgb = (251, 191, 36);

/// archify's box colors.
pub fn hue(kind: &str) -> Rgb {
    match kind {
        "frontend" => (34, 211, 238),
        "backend" => (52, 211, 153),
        "database" => (167, 139, 250),
        "cloud" => (251, 191, 36),
        "security" => (251, 113, 133),
        "messagebus" => (251, 146, 60),
        _ => (148, 163, 184),
    }
}

/// The color moved from a toward b by t (0 to 1).
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let f = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
    (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

/// Drops characters that drive the terminal (ESC and the like) and invisible ones. Diagrams and answers alike are treated as untrusted strings.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            c == '\n'
                || !(c.is_control()
                    || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}'))
        })
        .collect()
}

/// Puts it on one line.
pub fn flat(s: &str) -> String {
    clean(&s.replace(['\n', '\t', '\r'], " ")).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn wide(c: char) -> usize {
    c.width().unwrap_or(0)
}

pub fn width(s: &str) -> usize {
    s.chars().map(wide).sum()
}

/// As much as fits in room columns.
pub fn cut(s: &str, room: usize) -> String {
    let mut used = 0;
    s.chars()
        .take_while(|&c| {
            used += wide(c);
            used <= room
        })
        .collect()
}

/// When it doesn't fit, adds "…" so the cut shows.
pub fn trim(s: &str, room: usize) -> String {
    if width(s) <= room {
        s.into()
    } else if room < 2 {
        // A single letter left would read as another word ("denied" as "d"). Only show that something is there
        "…"[..room * "…".len()].into()
    } else {
        cut(s, room - 1) + "…"
    }
}

/// Wraps. A line doesn't start with punctuation such as a Japanese comma, and English words aren't split.
pub fn wrap(s: &str, room: usize) -> Vec<String> {
    const NOT_FIRST: &str = "、。，．）」』】！？…ー)]},.";
    let room = room.max(4);
    let mut out = Vec::new();
    for para in clean(s).split('\n') {
        let mut rest: Vec<char> = para.chars().collect();
        loop {
            let mut used = 0;
            let mut n = rest.iter().take_while(|&&c| { used += wide(c); used <= room }).count();
            if n >= rest.len() {
                out.push(rest.iter().collect());
                break;
            }
            let ascii = |c: char| c.is_ascii_graphic();
            if ascii(rest[n]) && ascii(rest[n - 1])
                && let Some(space) = rest[..n].iter().rposition(|&c| c == ' ' || !c.is_ascii())
                    && space > if rest[..n].iter().all(char::is_ascii) { 0 } else { n / 2 } {
                        n = space + 1;
                    }
            while n > 1 && NOT_FIRST.contains(rest[n]) && !ascii(rest[n - 1]) {
                n -= 1;
            }
            out.push(rest[..n].iter().collect::<String>().trim_end().to_string());
            rest = rest[n..].to_vec();
            while rest.first() == Some(&' ') {
                rest.remove(0);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_follows_the_locale() {
        let no = || None;
        assert!(japanese(None, None, Some("ja_JP.UTF-8"), no));
        assert!(japanese(Some("ja_JP.UTF-8"), None, Some("en_US.UTF-8"), no));
        assert!(!japanese(Some("en_US.UTF-8"), None, Some("ja_JP.UTF-8"), no), "LC_ALL comes first");
        assert!(japanese(Some(""), Some(""), Some("ja_JP.UTF-8"), no), "empty ones are skipped");
        assert!(!japanese(None, Some("C"), Some("ja_JP.UTF-8"), no));
        for other in ["C", "POSIX", "en_US.UTF-8"] {
            assert!(!japanese(None, None, Some(other), no), "{other}");
        }
        assert!(!japanese(None, None, None, no));
        // Nothing set: the OS language decides, and an English one stays English
        assert!(japanese(None, Some(""), None, || Some("ja_JP".into())));
        assert!(!japanese(None, None, None, || Some("en_US".into())));
        assert!(!japanese(None, None, Some("en_US.UTF-8"), || Some("ja_JP".into())), "a set LANG wins over the OS");
    }

    #[test]
    fn widths_count_full_width_letters() {
        assert_eq!(width("ログa"), 5);
        assert_eq!(cut("ログa", 3), "ロ");
        assert_eq!(trim("待ち受け", 5), "待ち…");
        assert_eq!(trim("待ち受け", 8), "待ち受け");
        assert_eq!((trim("denied", 1).as_str(), trim("denied", 0).as_str()), ("…", ""));
    }

    #[test]
    fn what_moves_a_terminal_is_dropped() {
        assert_eq!(clean("a\x1b[31mb\u{202e}c\u{9b}"), "a[31mbc");
        assert_eq!(flat(" a\n\tb "), "a b");
    }

    #[test]
    fn lines_fit_and_dont_begin_with_a_comma() {
        for room in 4..40 {
            for line in wrap(&"あいうえ、かきくけ。abc defg ".repeat(6), room) {
                assert!(width(&line) <= room, "{room}: {line}");
                assert!(!line.starts_with(['、', '。']), "{room}: {line}");
            }
        }
        assert_eq!(wrap("", 10), [""]);
        assert_eq!(wrap("aaa bbb ccc", 8), ["aaa bbb", "ccc"]);
        assert_eq!(wrap("Refund handling", 14), ["Refund", "handling"]);
        assert_eq!(wrap("a reconciliation", 14), ["a", "reconciliation"]);
        // A long word that can never fit doesn't stop it either
        assert!(wrap(&"x".repeat(100), 8).iter().all(|l| width(l) <= 8));
    }
}
