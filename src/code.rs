//! Reads the cited code from the file at that revision. Local changes aren't looked at.

use crate::text::{MUTE, Rgb, TEXT, clean, ja};
use crate::tr;
use std::path::Path;
use std::process::Command;

/// Characters of a line kept (a minified file can be one line of megabytes).
const LONG: usize = 500;

/// The file at that revision. Its path is inside the folder given as --repo (`./` makes git read from
/// there, as git grep does when it is a subfolder), and never leaves it.
pub fn file(repo: &Path, rev: &str, path: &str) -> Result<Vec<String>, String> {
    if rev.starts_with('-') || rev.is_empty() {
        return Err(tr!("版の名前が正しくない", "bad revision name").into());
    }
    if path.starts_with('/') || path.split('/').any(|c| c == "..") {
        return Err(if ja() { format!("{path} は --repo の外を指している") } else { format!("{path} points outside --repo") });
    }
    let out = Command::new("git").arg("-C").arg(repo).arg("show").arg(format!("{rev}:./{path}")).output().map_err(|e| if ja() { format!("git を実行できません：{e}") } else { format!("can't run git: {e}") })?;
    if !out.status.success() {
        let rev = &rev[..rev.len().min(8)];
        // git's own last word says why (no such path, no such revision, not a repository)
        let why = String::from_utf8_lossy(&out.stderr).lines().rev().map(str::trim).find(|l| !l.is_empty()).map(clean).unwrap_or_default();
        return Err(if ja() { format!("{rev} の {path} を読めない：{why}") } else { format!("can't read {path} at {rev}: {why}") });
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| short(clean(&l.replace('\t', "    ")))).collect())
}

/// A line cut at LONG characters, ending in … when it was longer.
fn short(l: String) -> String {
    if l.chars().count() > LONG { l.chars().take(LONG).collect::<String>() + "…" } else { l }
}

/// Lowercased words: split where there is no letter or digit, and where a capital follows a small letter (apiToken).
fn words(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut before = ' ';
    for c in s.chars() {
        if !c.is_ascii_alphanumeric() || (before.is_ascii_lowercase() && c.is_ascii_uppercase()) {
            out.push(String::new());
        }
        if c.is_ascii_alphanumeric() {
            out.last_mut().expect("one at least").push(c.to_ascii_lowercase());
        }
        before = c;
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Names a secret by its words (`api_token`, `apiKey`, `.npmrc`), not by a part of one (`tokenizer`).
/// file: a path, where key files and env files count too.
fn secret(s: &str, file: bool) -> bool {
    const NAMES: &[&str] = &["secret", "secrets", "token", "tokens", "password", "passwords", "passwd", "credential", "credentials", "apikey"];
    const FILES: &[&str] = &["env", "pem", "key", "keys", "npmrc", "netrc", "pgpass", "rsa", "ed25519", "p12", "pfx"];
    let w = words(s);
    w.iter().any(|w| NAMES.contains(&w.as_str()) || file && FILES.contains(&w.as_str()))
        || w.windows(2).any(|p| p[1] == "key" && ["api", "private", "access", "secret"].contains(&p[0].as_str()))
}

/// A line that sets a secret keeps its name, not its value: what follows the first = or : is hidden.
fn mask(text: &str) -> String {
    let b = text.as_bytes();
    let set = |i: usize| matches!(b[i], b'=' | b':') && !matches!(b.get(i + 1), Some(b'=' | b':' | b'>')) && !(i > 0 && matches!(b[i - 1], b'=' | b':' | b'!' | b'<' | b'>'));
    match (0..b.len()).find(|&i| set(i)) {
        Some(i) if secret(&text[..i], false) => format!("{} ***", &text[..=i]),
        _ => text.into(),
    }
}

/// Words that look like names (contain `_` or have a capital letter after the first). Ordinary English words aren't picked.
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

/// Lines where the name appears (at that revision). 2 lines per file, `max` lines in all. Lines that look like definitions first.
pub fn refs(repo: &Path, rev: &str, name: &str, max: usize) -> Vec<String> {
    if rev.starts_with('-') || rev.is_empty() {
        return vec![];
    }
    let Ok(out) = Command::new("git").arg("-C").arg(repo).args(["grep", "-n", "-w", "-F", "-e", name, rev, "--"]).output() else { return vec![] };
    let mut seen: Vec<&str> = vec![];
    let mut hits: Vec<(String, bool)> = vec![];
    let text = String::from_utf8_lossy(&out.stdout);
    for l in text.lines().filter_map(|l| l.strip_prefix(rev)?.strip_prefix(':')) {
        let mut parts = l.splitn(3, ':');
        let (path, n, code) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        if secret(path, true) || seen.iter().filter(|&&p| p == path).count() >= 2 {
            continue;
        }
        seen.push(path);
        let def = [" fn ", "func ", "def ", "class ", "struct ", "enum ", "protocol "].iter().any(|d| format!(" {l}").contains(d));
        hits.push((clean(&format!("{path}:{n}:{}", mask(code)).chars().take(200).collect::<String>()), def));
    }
    hits.sort_by_key(|h| !h.1);
    hits.into_iter().take(max).map(|h| h.0).collect()
}

/// The line and the lines around it.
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

/// Rough coloring: comments, strings, numbers, common words. The language isn't looked at.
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
        // ' may be a Rust lifetime, so it starts a string only when it is closed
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

    #[test]
    fn secrets_are_known_by_whole_words_and_a_line_setting_one_keeps_only_its_name() {
        for (s, file, is) in [("tokenizer.rs", true, false), (".envoy.rs", true, false), ("monkey", false, false), (".env", true, true), ("config/.env.local", true, true), ("keys/id_rsa", true, true), (".npmrc", true, true), ("accessKey", false, true), ("PRIVATE_KEY", false, true), ("db_password", false, true)] {
            assert_eq!(secret(s, file), is, "{s}");
        }
        for (line, shown) in [
            ("let api_token = \"abcd1234\";", "let api_token = ***"),
            ("  apiKey: 'x',", "  apiKey: ***"),
            ("fn tokenize(x: u8) {}", "fn tokenize(x: u8) {}"),
            ("if token == other {", "if token == other {"),
            ("secrets => none", "secrets => none"),
        ] {
            assert_eq!(mask(line), shown);
        }
    }

    #[test]
    fn a_subfolder_repo_reads_its_own_files_and_nothing_outside() {
        let d = std::env::temp_dir().join(format!("diagwalk-sub-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub/keys")).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).status().unwrap().success());
        git(&["init", "-q"]);
        std::fs::write(d.join("out.rs"), "outside tokenize\n").unwrap();
        std::fs::write(d.join("sub/in.rs"), format!("{}\nlet api_token = tokenize(\"abcd1234\");\nfn tokenize(x: u8) {{}}\n", "x".repeat(600))).unwrap();
        for f in ["tokenizer.rs", ".envoy.rs", "keys/id_rsa", ".npmrc"] {
            std::fs::write(d.join("sub").join(f), "tokenize\n").unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "x"]);
        let sub = d.join("sub");
        let lines = file(&sub, "HEAD", "in.rs").unwrap();
        assert_eq!((lines[0].chars().count(), lines[0].ends_with('…'), lines.len()), (LONG + 1, true, 3));
        for path in ["../out.rs", "/etc/hosts", "a/../../out.rs"] {
            assert!(file(&sub, "HEAD", path).unwrap_err().contains("--repo"), "{path}");
        }
        // What git said comes after the colon
        assert!(!file(&sub, "HEAD", "no.rs").unwrap_err().ends_with('：'));
        let mut hits = refs(&sub, "HEAD", "tokenize", 10);
        hits.sort();
        assert_eq!(hits, [".envoy.rs:1:tokenize", "in.rs:2:let api_token = ***", "in.rs:3:fn tokenize(x: u8) {}", "tokenizer.rs:1:tokenize"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
