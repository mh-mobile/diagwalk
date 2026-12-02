//! 文字の幅、色、AI が書いた文字列の手入れ。

use unicode_width::UnicodeWidthChar;

pub type Rgb = (u8, u8, u8);
pub const BG: Rgb = (13, 19, 33);
pub const DARK: Rgb = (8, 12, 21);
pub const LINE: Rgb = (125, 145, 175);
pub const TEXT: Rgb = (236, 242, 250);
pub const MUTE: Rgb = (135, 150, 175);
pub const MARK: Rgb = (251, 191, 36);

/// archify の箱の色。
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

/// a から b へ、t（0〜1）だけ寄せた色。
pub fn mix(a: Rgb, b: Rgb, t: f64) -> Rgb {
    let f = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round().clamp(0.0, 255.0) as u8;
    (f(a.0, b.0), f(a.1, b.1), f(a.2, b.2))
}

/// 端末を動かす文字（ESC など）と、見えない文字を落とす。図も答えも、信用できない文字列として扱う。
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            c == '\n'
                || !(c.is_control()
                    || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{e0000}'..='\u{e0fff}'))
        })
        .collect()
}

/// 1 行にまとめる。
pub fn flat(s: &str) -> String {
    clean(&s.replace(['\n', '\t', '\r'], " ")).split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn wide(c: char) -> usize {
    c.width().unwrap_or(0)
}

pub fn width(s: &str) -> usize {
    s.chars().map(wide).sum()
}

/// room 桁に入るところまで。
pub fn cut(s: &str, room: usize) -> String {
    let mut used = 0;
    s.chars()
        .take_while(|&c| {
            used += wide(c);
            used <= room
        })
        .collect()
}

/// 入りきらないときは、切れたことが分かるように「…」を付ける。
pub fn trim(s: &str, room: usize) -> String {
    if width(s) <= room {
        s.into()
    } else if room < 2 {
        // 1 字だけ残すと別の言葉に読める（「denied」が「d」）。あることだけ示す
        "…"[..room * "…".len()].into()
    } else {
        cut(s, room - 1) + "…"
    }
}

/// 折り返す。行頭に「、」などを置かず、英単語の途中では切らない。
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
        // 全部が入らない長い単語でも止まらない
        assert!(wrap(&"x".repeat(100), 8).iter().all(|l| width(l) <= 8));
    }
}
