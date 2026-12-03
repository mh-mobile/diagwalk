//! 根拠のコードを、その版のファイルから読む。手元の変更は見ない。

use crate::text::{MUTE, Rgb, TEXT, clean, ja};
use crate::tr;
use std::path::Path;
use std::process::Command;

pub fn file(repo: &Path, rev: &str, path: &str) -> Result<Vec<String>, String> {
    if rev.starts_with('-') || rev.is_empty() {
        return Err(tr!("版の名前が正しくない", "bad revision name").into());
    }
    let out = Command::new("git").arg("-C").arg(repo).arg("show").arg(format!("{rev}:{path}")).output().map_err(|e| if ja() { format!("git を実行できません：{e}") } else { format!("can't run git: {e}") })?;
    if !out.status.success() {
        let rev = &rev[..rev.len().min(8)];
        return Err(if ja() { format!("{path} が、{rev} にない") } else { format!("{path} isn't in {rev}") });
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| clean(&l.replace('\t', "    "))).collect())
}

/// 名前らしい語（`_` を含むか、途中に大文字がある）。英語のふつうの語は拾わない。
pub fn names(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = vec![];
    for w in text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 4 && w.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && (w.contains('_') || w.chars().skip(1).any(|c| c.is_ascii_uppercase())) && w.chars().any(|c| c.is_ascii_lowercase()))
    {
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out.truncate(3);
    out
}

/// その名前が出てくる行（その版で）。1 ファイル 2 行、全部で `max` 行まで。定義らしい行を先に。
pub fn refs(repo: &Path, rev: &str, name: &str, max: usize) -> Vec<String> {
    if rev.starts_with('-') || rev.is_empty() {
        return vec![];
    }
    let Ok(out) = Command::new("git").arg("-C").arg(repo).args(["grep", "-n", "-w", "-F", "-e", name, rev, "--"]).output() else { return vec![] };
    let mut seen: Vec<&str> = vec![];
    let mut hits: Vec<(String, bool)> = vec![];
    let text = String::from_utf8_lossy(&out.stdout);
    for l in text.lines().filter_map(|l| l.strip_prefix(rev)?.strip_prefix(':')) {
        let path = l.split(':').next().unwrap_or("");
        let secret = ["secret", "credential", ".env", ".pem", ".key", "token"].iter().any(|s| path.to_lowercase().contains(s));
        if secret || seen.iter().filter(|&&p| p == path).count() >= 2 {
            continue;
        }
        seen.push(path);
        let def = [" fn ", "func ", "def ", "class ", "struct ", "enum ", "protocol "].iter().any(|d| format!(" {l}").contains(d));
        hits.push((clean(&l.chars().take(200).collect::<String>()), def));
    }
    hits.sort_by_key(|h| !h.1);
    hits.into_iter().take(max).map(|h| h.0).collect()
}

/// その行と、前後の行。
pub fn around(lines: &[String], line: usize, n: usize) -> String {
    let (from, to) = (line.saturating_sub(n + 1), (line + n).min(lines.len()));
    lines.get(from..to).unwrap_or(&[]).iter().enumerate().map(|(i, l)| format!("{}: {l}\n", from + i + 1)).collect()
}

const WORDS: &[&str] = &[
    "fn", "func", "let", "var", "const", "mut", "pub", "public", "private", "static", "struct", "enum", "impl", "trait", "class", "protocol", "extension", "interface", "type", "use",
    "import", "from", "export", "mod", "if", "else", "guard", "match", "switch", "case", "default", "for", "while", "loop", "in", "break", "continue", "return", "throw", "throws", "try",
    "catch", "do", "async", "await", "def", "lambda", "with", "as", "is", "not", "and", "or", "self", "Self", "this", "nil", "null", "None", "Some", "Ok", "Err", "true", "false", "True",
    "False", "where", "move", "ref", "new", "package", "end", "unsafe", "defer", "go", "func", "override", "final", "init", "some", "any",
];

/// だいたいの色分け：コメント、文字列、数、よくある語。言語は見ない。
pub fn colors(line: &str) -> Vec<(String, Rgb)> {
    let (string, number, word) = ((134, 220, 170), (251, 191, 120), (150, 170, 255));
    let mut out: Vec<(String, Rgb)> = vec![];
    let mut add = |s: String, c: Rgb| match out.last_mut() {
        Some(last) if last.1 == c => last.0.push_str(&s),
        _ => out.push((s, c)),
    };
    let chars: Vec<char> = line.chars().collect();
    let trimmed = line.trim_start();
    let hash = trimmed.starts_with("# ") || trimmed.starts_with("#!") || trimmed == "#";
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1);
        if hash || c == '/' && (next == Some(&'/') || next == Some(&'*')) || trimmed.starts_with("* ") {
            add(chars[i..].iter().collect(), MUTE);
            break;
        }
        // ' は、Rust の lifetime かもしれないので、閉じているときだけ文字列とする
        let close = || (i + 1..chars.len()).find(|&j| chars[j] == c && chars[j - 1] != '\\');
        if matches!(c, '"' | '`') || c == '\'' && close().is_some_and(|j| j - i <= 24) {
            let end = close().unwrap_or(chars.len() - 1);
            add(chars[i..=end].iter().collect(), string);
            i = end + 1;
        } else if c.is_alphanumeric() || c == '_' {
            let end = (i..chars.len()).find(|&j| !(chars[j].is_alphanumeric() || chars[j] == '_')).unwrap_or(chars.len());
            let s: String = chars[i..end].iter().collect();
            let color = if c.is_ascii_digit() { number } else if WORDS.contains(&s.as_str()) { word } else { TEXT };
            add(s, color);
            i = end;
        } else {
            add(c.to_string(), if c.is_whitespace() { TEXT } else { (170, 185, 210) });
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coloring_keeps_every_letter() {
        for l in ["", "  let x = \"a // b\"; // 終わり", "fn f<'a>(x: &'a str) -> char { 'x' }", "# コメント", "s = 'it", "\"開いたまま", "a / b * c", "日本語のコード = 1.5e3", " * doc"] {
            assert_eq!(colors(l).iter().map(|(s, _)| s.as_str()).collect::<String>(), l);
        }
        let c = colors("let x = \"a // b\"; // 終");
        assert_eq!(c.last().unwrap(), &("// 終".to_string(), MUTE));
        assert!(c.iter().any(|(s, _)| s == "\"a // b\""));
    }

    #[test]
    fn only_names_are_looked_up() {
        assert_eq!(names("rr_device_way と look と README と DeviceSession の HTML、rr_device_way"), ["rr_device_way", "DeviceSession"]);
    }

    #[test]
    fn a_file_is_read_as_of_its_commit() {
        let d = std::env::temp_dir().join(format!("diagwalk-code-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        git(&["init", "-q"]);
        std::fs::write(d.join("f.rs"), "one\n\ttwo\x1b[31m\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "x"]);
        std::fs::write(d.join("f.rs"), "changed\n").unwrap();
        let lines = file(&d, "HEAD", "f.rs").unwrap();
        assert_eq!(lines, ["one", "    two[31m"]);
        assert_eq!(around(&lines, 2, 0), "2:     two[31m\n");
        assert_eq!(around(&lines, 99, 3), "");
        for (rev, path) in [("HEAD", "no.rs"), ("nothere", "f.rs"), ("--help", "f.rs"), ("", "f.rs")] {
            assert!(file(&d, rev, path).is_err(), "{rev} {path}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }
}
