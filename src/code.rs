//! Reads the cited code from the file at that revision, and tells which cited files have changed since.

use crate::svg::Source;
use crate::text::{MUTE, Rgb, TEXT, clean, ja};
use crate::tr;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::process::Command;

/// Characters of a line kept (a minified file can be one line of megabytes).
const LONG: usize = 500;

/// The file at that revision. Its path is inside the folder given as --repo (`./` makes git read from
/// there, as git grep does when it is a subfolder), and never leaves it. A bare repository (or a .git
/// folder) has no working tree to be in: there the path is from the top.
pub fn file(repo: &Path, rev: &str, path: &str) -> Result<Vec<String>, String> {
    if rev.starts_with('-') || rev.is_empty() {
        return Err(tr!("版の名前が正しくない", "bad revision name").into());
    }
    if path.starts_with('/') || path.split('/').any(|c| c == "..") {
        return Err(if ja() { format!("{path} は --repo の外を指している") } else { format!("{path} points outside --repo") });
    }
    let git = |args: &[&str]| Command::new("git").arg("-C").arg(repo).args(args).output().map_err(|e| if ja() { format!("git を実行できません：{e}") } else { format!("can't run git: {e}") });
    let mut out = git(&["show", &format!("{rev}:./{path}")])?;
    if !out.status.success() && git(&["rev-parse", "--is-inside-work-tree"]).is_ok_and(|o| o.stdout.trim_ascii() == b"false") {
        out = git(&["show", &format!("{rev}:{path}")])?;
    }
    if !out.status.success() {
        let rev = &rev[..rev.len().min(8)];
        // git's own last word says why (no such path, no such revision, not a repository). The path is on the pane's top row
        let why = String::from_utf8_lossy(&out.stderr).lines().rev().map(str::trim).find(|l| !l.is_empty()).map(clean).unwrap_or_default();
        return Err(if ja() { format!("{rev} で読めない：{why}") } else { format!("can't read it at {rev}: {why}") });
    }
    Ok(shown(&out.stdout))
}

/// The file as it is now in the working tree (it may have changed since the revision). The same paths as `file`.
pub fn now(repo: &Path, path: &str) -> Result<Vec<String>, String> {
    if path.starts_with('/') || path.split('/').any(|c| c == "..") || !inside(repo, path) {
        return Err(if ja() { format!("{path} は --repo の外を指している") } else { format!("{path} points outside --repo") });
    }
    // What is shown can reach the agent (a question, MCP look): not an uncommitted secret, as with the cited lines
    let target = repo.join(path).canonicalize().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    if [path, target.as_str()].iter().any(|p| hidden(p) || p.split('/').any(|c| c == ".git")) {
        return Err(tr!("秘密のファイルらしい名前なので、今のファイルは開かない", "Looks like a file of secrets by its name: not opened as it is now").into());
    }
    std::fs::read(repo.join(path)).map(|b| shown(&b)).map_err(|e| if ja() { format!("今のファイルを読めない：{e}") } else { format!("can't read the file as it is now: {e}") })
}

/// Whether the path, its links followed, is still in the folder (a link may point anywhere). One that isn't there is.
fn inside(repo: &Path, path: &str) -> bool {
    match (repo.join(path).canonicalize(), repo.canonicalize()) {
        (Ok(full), Ok(repo)) => full.starts_with(repo),
        _ => true,
    }
}

/// Lines as shown: tabs as spaces, control characters out, each cut at LONG.
fn shown(b: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(b).lines().map(|l| short(clean(&l.replace('\t', "    ")))).collect()
}

/// The cited files that differ in the working tree from the revision (changed in a later commit, or
/// being edited, or gone). Unknown counts as unchanged: no such revision or path, no working tree, no git.
/// The whole file is compared, so a change far from the cited line marks it too.
pub fn changed(repo: &Path, rev: &str, paths: &[String]) -> HashSet<String> {
    if rev.starts_with('-') || rev.is_empty() {
        return HashSet::new();
    }
    // Not git diff: it refreshes the index, taking its lock from the user's own git (even with --no-optional-locks).
    // The copy at the revision is read without filters, and line ends are let be (a checkout may turn them into CRLF)
    let then = |path: &str| Command::new("git").arg("-C").arg(repo).args(["cat-file", "blob", &format!("{rev}:./{path}")]).output().ok().filter(|o| o.status.success()).map(|o| o.stdout);
    let lf = |b: Vec<u8>| b.into_iter().filter(|&c| c != b'\r').collect::<Vec<u8>>();
    let differs = |path: &String| {
        // `./` fails in a bare repository (no working tree to compare with)
        let Some(then) = then(path) else { return false };
        std::fs::read(repo.join(path)).map_or(true, |now| lf(now) != lf(then))
    };
    paths.iter().filter(|p| !p.starts_with('/') && !p.split('/').any(|c| c == "..")).filter(|p| differs(p)).cloned().collect()
}

/// What the cited lines say: (box, which of its sources) → the line's text, trimmed; None when the file has no such line.
/// Absent when the file couldn't be read.
pub type Cited = HashMap<(usize, usize), Option<String>>;

/// What each cited line says at the revision it is cited at (see Diagram::cited), so a citation pointing at a blank line
/// or a `}` shows. Each file is read once.
/// It goes to the agent too (--print), so secrets are kept out as when asking: no files named as secret, no values.
pub fn cited(repo: &Path, sources: &[((usize, usize), String, Source)]) -> Cited {
    let mut files: HashMap<(&str, &str), Option<Vec<String>>> = HashMap::new();
    let mut out = Cited::new();
    for (at, rev, s) in sources {
        if hidden(&s.path) {
            continue;
        }
        if let Some(lines) = files.entry((rev, &s.path)).or_insert_with(|| file(repo, rev, &s.path).ok()) {
            out.insert(*at, s.line.checked_sub(1).and_then(|i| lines.get(i)).map(|l| mask(l.trim())));
        }
    }
    out
}

/// A cited line as shown: its text, or what is wrong with it.
pub fn said(line: &Option<String>) -> &str {
    match line.as_deref() {
        None => tr!("（その行はない）", "(no such line)"),
        Some("") => tr!("（空行）", "(blank line)"),
        Some(s) => s,
    }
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

/// Names a secret by its words (`api_token`, `apiKey`), not by a part of one (`tokenizer`).
fn secret(s: &str) -> bool {
    const NAMES: &[&str] = &["secret", "secrets", "token", "tokens", "password", "passwords", "passwd", "credential", "credentials", "apikey"];
    let w = words(s);
    w.iter().any(|w| NAMES.contains(&w.as_str())) || w.windows(2).any(|p| p[1] == "key" && ["api", "private", "access", "secret"].contains(&p[0].as_str()))
}

/// A file that holds secrets, by its name: env files, keys, credentials (not `token.rs` or `key_event.rs`).
fn hidden(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    // A copy left beside it (`secrets.yml.bak`) is the same file
    let base = [".bak", ".orig", ".old"].iter().find_map(|s| name.strip_suffix(s)).unwrap_or(&name);
    let ext = base.rsplit_once('.').map_or("", |n| n.1);
    // Code named for secrets (`client_secret.rs`) is code; any other file so named is hidden (secrets.yml, dbCredentials.json,
    // new_user_credentials.csv, secret.tfvars)
    let code = ["rs", "py", "rb", "ts", "tsx", "js", "jsx", "mjs", "cjs", "go", "java", "kt", "kts", "swift", "c", "h", "cc", "cpp", "hpp", "cs", "php", "scala", "ex", "exs", "m", "mm", "dart", "lua", "vue", "svelte"].contains(&ext);
    let stem = path.rsplit('/').next().unwrap_or(path).split('.').find(|s| !s.is_empty()).unwrap_or("");
    name == ".env" || [".env.", ".env-", ".env_"].iter().any(|p| name.starts_with(p)) || [".envrc", ".npmrc", ".netrc", ".pgpass", ".git-credentials"].contains(&name.as_str())
        || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].iter().any(|p| name.starts_with(p))
        || !code && words(stem).iter().any(|w| ["secret", "secrets", "credential", "credentials"].contains(&w.as_str()))
        || ["pem", "key", "p12", "pfx", "jks", "keystore", "env"].contains(&ext)
}

/// A line that sets a secret to a value keeps its name, not the value: from that = or : on, it is hidden.
/// Every = : := ?= += ||= => is looked at; the name is the word just before it. The value counts when it starts
/// with a number, holds a quoted string, or (not after =>) is a bare word as in .env, YAML and query strings
/// (`password: hunter2`, `api_key=x&y=1`). Code isn't: a statement (`;` at the end, `&` first), calls and types
/// (`tokens: &[Token]`, `token = lexer.next_token()`, `password: str`), the same name or a field
/// (`self.token = token`, `key = cfg.api_key`). A password in a URL or a Bearer token is hidden whatever the name.
fn mask(text: &str) -> String {
    const TYPES: &[&str] = &["str", "string", "String", "bytes", "int", "number", "bool", "boolean", "any", "None", "null", "nil", "undefined"];
    const HOLDERS: &[&str] = &["self", "this", "cls", "args", "opts", "options", "cfg", "config", "conf", "ctx", "context", "params", "settings", "env", "os", "process", "req", "request", "session", "state", "props"];
    let b = text.as_bytes();
    for (i, &c) in b.iter().enumerate() {
        let (before, after) = (i.checked_sub(1).map(|j| b[j]), b.get(i + 1).copied());
        let arrow = c == b'=' && after == Some(b'>');
        let set = match c {
            b'=' => !matches!(after, Some(b'=' | b'~')) && !matches!(before, Some(b'=' | b'!' | b'<' | b'>')),
            b':' => !matches!(after, Some(b':' | b'=')) && before != Some(b':'),
            _ => false,
        };
        if !set {
            continue;
        }
        let name = text[..i].trim_end_matches([':', '?', '+', '|', '&']).trim_end().trim_end_matches(['"', '\'']);
        // The ASCII name at its end (counted in bytes: an ASCII byte is never inside a longer character)
        let name = &name[name.len() - name.bytes().rev().take_while(|b| b.is_ascii_alphanumeric() || b"_-.".contains(b)).count()..];
        let value = text[i + 1..].trim_start_matches('>').trim();
        // A statement's ; isn't part of the value, nor a reference's & (`&args.password;`; a YAML anchor `&pw x` stays)
        let v = value.strip_suffix(';').unwrap_or(value).trim_end().trim_start_matches('&');
        // Another variable: the same name (`self.token = token`), or a field of something code holds (`cfg.api_key`)
        let held = v.split_once('.').is_some_and(|(h, _)| HOLDERS.contains(&h));
        let variable = v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.') && (held || words(name).last() == words(v).last());
        let code = v.contains(|c: char| "()[]{}<>,".contains(c)) || [" == ", " != ", " && ", " || ", " ? "].iter().any(|o| v.contains(o));
        let bare = !arrow && !v.is_empty() && !code && !TYPES.contains(&v) && !variable;
        let literal = value.starts_with(|c: char| c.is_ascii_digit()) || quoted(value) || bare;
        if literal && secret(name) {
            let end = if arrow { i + 1 } else { i };
            return format!("{} ***", &text[..=end]);
        }
    }
    let mut s = text.to_string();
    // scheme://user:password@host
    if let Some(a) = s.find("://").map(|a| a + 3)
        && let Some(at) = s[a..].find('@').map(|at| a + at)
        && !s[a..at].contains(['/', ' '])
        && let Some(c) = s[a..at].find(':').map(|c| a + c + 1)
    {
        s.replace_range(c..at, "***");
    }
    if let Some(t) = s.find("Bearer ").map(|t| t + 7) {
        let end = s[t..].find(|c: char| c.is_whitespace() || "\"'`,;)".contains(c)).map_or(s.len(), |e| t + e);
        if end > t {
            s.replace_range(t..end, "***");
        }
    }
    s
}

/// A quoted string in a value: at its start, or an argument or a fallback (after `(` `,` `|` `?` `:`), and closed.
/// Not a Rust lifetime (`&'a str`, `Token<'a, 'b>`), a char compared (`c == 'x'`), an index (`h['k']`) or an apostrophe
/// in a comment. Double quotes and backticks anywhere.
fn quoted(value: &str) -> bool {
    value.contains(['"', '`'])
        || value.match_indices('\'').any(|(j, _)| {
            let before = value[..j].trim_end();
            let rest = &value[j + 1..];
            (before.is_empty() || before.ends_with(['(', ',', '|', '?', ':', '+'])) && rest.find('\'').is_some_and(|k| k > 0 && !rest[k + 1..].starts_with(|c: char| c.is_alphanumeric()))
        })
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
        if hidden(path) || seen.iter().filter(|&&p| p == path).count() >= 2 {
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
    fn no_line_makes_the_guesses_panic() {
        // Lines of every shape the guesses look at, with a character of 2, 3 or 4 bytes (or an invisible one) at every place
        let lines = ["let api_token = \"abcd\";", "  'password' => 'x',", "a: b", "x=1&y=2", "postgres://u:p@h/x", "Bearer abc", "< /question>", "Vec<Code>", "a.env.bak", ".env-x", "id_rsa", "</diagram>", "fn f<'a>(t: &'a str)"];
        for line in lines {
            for extra in ["é", "注", "\u{3164}", "\u{200b}", "🙂"] {
                for (i, _) in line.char_indices().chain([(line.len(), ' ')]) {
                    let s = format!("{}{extra}{}", &line[..i], &line[i..]);
                    let _ = (mask(&s), hidden(&s), crate::talk::data(&s), names(&s));
                }
            }
        }
    }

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
        // The .git folder (as a bare repository) has no working tree: the path is from the top
        assert_eq!(file(&d.join(".git"), "HEAD", "f.rs").unwrap(), lines);
        assert!(file(&d.join(".git"), "HEAD", "no.rs").is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn secrets_are_known_by_whole_words_and_a_line_setting_one_keeps_only_its_name() {
        for (s, is) in [("tokenizer", false), ("monkey", false), ("accessKey", true), ("PRIVATE_KEY", true), ("db_password", true)] {
            assert_eq!(secret(s), is, "{s}");
        }
        // Files by their names, not by a word anywhere in the path
        for (path, is) in [
            ("tokenizer.rs", false), (".envoy.rs", false), ("src/lexer/token.rs", false), ("src/key_event.rs", false), ("ui/keys/mod.rs", false), ("src/env.rs", false),
            ("auth/password_reset.rs", false), ("app/passwords_controller.rb", false),
            (".env", true), ("config/.env.local", true), ("keys/id_rsa", true), (".npmrc", true), ("certs/server.pem", true), ("tls.key", true), ("docs/secrets.md", true), ("credentials.json", true),
            ("deploy/prod.env", true), (".env-local", true), (".env_prod", true), ("config/secret_key.txt", true), ("app/secretary.rb", false),
            ("config/dbCredentials.json", true), ("creds/secret", true), ("src/credential_provider.rs", false), ("auth/client_secret.rs", false), ("app/secrets_controller.rb", false),
            ("aws/new_user_credentials.csv", true), ("config/secrets.yml.bak", true), ("infra/secret.tfvars", true), ("certs/tls.key.orig", true),
        ] {
            assert_eq!(hidden(path), is, "{path}");
        }
        for (line, shown) in [
            ("let api_token = \"abcd1234\";", "let api_token = ***"),
            ("  apiKey: 'x',", "  apiKey: ***"),
            ("let api_token = tokenize(\"abcd1234\");", "let api_token = ***"),
            // Not the first separator, or one of two characters
            ("const cfg = { apiKey: \"sk-live-123\" };", "const cfg = { apiKey: ***"),
            ("{\"user\": \"a\", \"password\": \"hunter2\"}", "{\"user\": \"a\", \"password\": ***"),
            ("let c = Client::new(api_token = \"abc\");", "let c = Client::new(api_token = ***"),
            ("token := \"abc\"", "token := ***"),
            ("API_TOKEN ?= abc", "API_TOKEN ?= ***"),
            ("\"password\" : \"p\"", "\"password\" : ***"),
            // A bare value, as in .env and YAML
            ("password: hunter2", "password: ***"),
            ("export API_TOKEN=abc", "export API_TOKEN= ***"),
            ("passwd\t=\tp", "passwd\t= ***"),
            // A quoted value as an argument or a fallback, an arrow or a compound assignment, a value before &
            ("api_key = os.environ.get('API_KEY', 'sk-live-1')", "api_key = ***"),
            ("const API_KEY = process.env.KEY || 'sk-live-1';", "const API_KEY = ***"),
            ("  password: ENV.fetch('X', 'hunter2')", "  password: ***"),
            ("  'password' => 'hunter2',", "  'password' => ***"),
            ("  :password => \"hunter2\",", "  :password => ***"),
            ("GET /x?api_key=sk-1&x=1", "GET /x?api_key= ***"),
            ("token += \"abc\"", "token += ***"),
            ("token ||= \"abc\"", "token ||= ***"),
            // Code that only names one
            ("fn tokenize(x: u8) {}", "fn tokenize(x: u8) {}"),
            ("if token == other {", "if token == other {"),
            ("secrets => none", "secrets => none"),
            ("fn parse(tokens: &[Token]) -> Ast {", "fn parse(tokens: &[Token]) -> Ast {"),
            ("pub fn refresh_token(&self, client: &Client) -> Result<Token> {", "pub fn refresh_token(&self, client: &Client) -> Result<Token> {"),
            ("fn check_password(input: &str, hash: &str) -> bool {", "fn check_password(input: &str, hash: &str) -> bool {"),
            ("struct TokenStream { tokens: Vec<Token> }", "struct TokenStream { tokens: Vec<Token> }"),
            ("let token = lexer.next_token();", "let token = lexer.next_token();"),
            ("token: Token::Eof,", "token: Token::Eof,"),
            ("fn auth<'a>(token: &'a str) -> Foo<'a> {", "fn auth<'a>(token: &'a str) -> Foo<'a> {"),
            ("    token => token.trim(),", "    token => token.trim(),"),
            // Statements, fields, the same name, types, a char compared, an index, a comment's apostrophe, lifetimes
            ("this.token = token;", "this.token = token;"),
            ("self.password = password", "self.password = password"),
            ("  token: string;", "  token: string;"),
            ("  password?: string;", "  password?: string;"),
            ("    password: str", "    password: str"),
            ("let token = self.token;", "let token = self.token;"),
            ("let password = &args.password;", "let password = &args.password;"),
            ("key = cfg.api_key", "key = cfg.api_key"),
            ("token: Option<String>, // the agent's token", "token: Option<String>, // the agent's token"),
            ("token = get_token()  # don't log it", "token = get_token()  # don't log it"),
            ("auth_token = req.headers['authorization']", "auth_token = req.headers['authorization']"),
            ("let api_key = c == 'x';", "let api_key = c == 'x';"),
            ("fn parse(token: Token<'a, 'b>) -> Ast<'a> {", "fn parse(token: Token<'a, 'b>) -> Ast<'a> {"),
            // Whatever the name: a password in a URL, a Bearer token
            ("DATABASE_URL=postgres://app:hunter2@db:5432/x", "DATABASE_URL=postgres://app:***@db:5432/x"),
            ("  \"Authorization\": \"Bearer sk-abc\",", "  \"Authorization\": \"Bearer ***\","),
            ("see https://example.com:8080/a@b", "see https://example.com:8080/a@b"),
            ("    token: &str", "    token: &str"),
            // Values that end a statement, a YAML anchor, dotted values that aren't fields, a string added on
            ("export TOKEN=abc;", "export TOKEN= ***"),
            ("token = abc123;", "token = ***"),
            ("password: hunter2;", "password: ***"),
            ("CONN=Server=db;Password=hunter2;", "CONN=Server=db;Password= ***"),
            ("password: &pw hunter2", "password: ***"),
            ("password: hunter2.example", "password: ***"),
            ("spring.datasource.password=secret.value.here", "spring.datasource.password= ***"),
            ("const password = base() + 'hunter2';", "const password = ***"),
            // Not ASCII before the name or in the value
            ("// 注意: foo_bar", "// 注意: foo_bar"),
            ("\"名前\": \"x\"", "\"名前\": \"x\""),
            ("café=1", "café=1"),
            ("設定のpassword = \"パス\"", "設定のpassword = ***"),
            ("token = session.current", "token = session.current"),
            ("    def verify_password(self, raw: str) -> bool:", "    def verify_password(self, raw: str) -> bool:"),
        ] {
            assert_eq!(mask(line), shown, "{line}");
        }
    }

    #[test]
    fn cited_files_changed_since_the_revision_are_found_in_the_working_tree() {
        let d = std::env::temp_dir().join(format!("diagwalk-changed-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).status().unwrap().success());
        git(&["init", "-q"]);
        for f in ["edited.rs", "committed.rs", "same.rs", "a b.rs", "sub/in.rs", "out.rs", "deleted.rs", "crlf.rs"] {
            std::fs::write(d.join(f), "one\n").unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "x"]);
        let rev = String::from_utf8(Command::new("git").arg("-C").arg(&d).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap().trim().to_string();
        for f in ["committed.rs", "out.rs"] {
            std::fs::write(d.join(f), "two\n").unwrap();
        }
        git(&["commit", "-qam", "y"]);
        for f in ["edited.rs", "a b.rs", "sub/in.rs"] {
            std::fs::write(d.join(f), "two\n").unwrap();
        }
        std::fs::remove_file(d.join("deleted.rs")).unwrap();
        std::fs::write(d.join("crlf.rs"), "one\r\n").unwrap();
        // Touched long ago, same content: the index could be refreshed with its new time
        std::fs::File::options().write(true).open(d.join("same.rs")).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000)).unwrap();
        let paths = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let index = std::fs::read(d.join(".git/index")).unwrap();
        let mut found: Vec<String> = changed(&d, &rev, &paths(&["edited.rs", "committed.rs", "same.rs", "a b.rs", "*.rs", "gone.rs", "../out.rs", "deleted.rs", "crlf.rs"])).into_iter().collect();
        assert!(std::fs::read(d.join(".git/index")).unwrap() == index, "the index isn't rewritten (its lock is the user's git's)");
        found.sort();
        assert_eq!(found, ["a b.rs", "committed.rs", "deleted.rs", "edited.rs"], "a path is taken as it is, not as a pattern; line ends don't count");
        // In a subfolder given as --repo, paths are from there, and outside isn't looked at
        assert_eq!(changed(&d.join("sub"), &rev, &paths(&["in.rs", "../out.rs"])), HashSet::from(["in.rs".to_string()]));
        for (repo, rev) in [(d.clone(), "--help"), (d.clone(), ""), (d.clone(), "nothere"), (d.join(".git"), rev.as_str())] {
            assert!(changed(&repo, rev, &paths(&["edited.rs"])).is_empty(), "unknown is unchanged: {rev}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_file_as_it_is_now_is_read_only_inside_the_repository() {
        let d = std::env::temp_dir().join(format!("diagwalk-now-file-{}", std::process::id()));
        std::fs::create_dir_all(d.join("r/sub")).unwrap();
        std::fs::write(d.join("r/sub/a.rs"), "a\tb\r\nc\n").unwrap();
        std::fs::write(d.join("outside.rs"), "secret\n").unwrap();
        std::os::unix::fs::symlink(d.join("outside.rs"), d.join("r/out.rs")).unwrap();
        std::os::unix::fs::symlink("sub/a.rs", d.join("r/in.rs")).unwrap();
        let r = d.join("r");
        assert_eq!(now(&r, "sub/a.rs"), Ok(vec!["a    b".to_string(), "c".to_string()]));
        assert_eq!(now(&r, "in.rs").map(|l| l.len()), Ok(2), "a link inside is followed");
        for path in ["out.rs", "../outside.rs", "/etc/hosts"] {
            assert!(now(&r, path).is_err_and(|e| e.contains("--repo の外")), "{path}");
        }
        assert!(now(&r, "gone.rs").is_err_and(|e| e.starts_with("今のファイルを読めない")));
        // Not a file of secrets, nor git's own, even behind a link with another name
        std::fs::create_dir_all(d.join("r/.git")).unwrap();
        for f in [".env", ".git/config"] {
            std::fs::write(d.join("r").join(f), "API_TOKEN=supersecret\n").unwrap();
        }
        std::os::unix::fs::symlink(".env", d.join("r/settings.rs")).unwrap();
        for path in [".env", ".git/config", "settings.rs"] {
            assert!(now(&r, path).is_err_and(|e| e.starts_with("秘密のファイルらしい")), "{path}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_cited_line_is_read_at_the_revision_once_per_file() {
        let d = std::env::temp_dir().join(format!("diagwalk-cited-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=t@example.com"]).args(args).status().unwrap().success());
        git(&["init", "-q"]);
        std::fs::write(d.join("a.rs"), "fn handle() {\n\n    }\n").unwrap();
        std::fs::write(d.join(".env"), "A=1\n").unwrap();
        std::fs::write(d.join("c.rs"), "let api_token = \"abcd\";\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "x"]);
        let rev = String::from_utf8(Command::new("git").arg("-C").arg(&d).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap().trim().to_string();
        std::fs::write(d.join("a.rs"), "now\n").unwrap();
        let src = |path: &str, line| Source { path: path.into(), line, label: String::new() };
        // Source k of box 0, at the revision
        let at = |list: &[Source]| cited(&d, &list.iter().enumerate().map(|(k, s)| ((0, k), rev.clone(), s.clone())).collect::<Vec<_>>());
        let found = at(&[src("a.rs", 1), src("a.rs", 2), src("a.rs", 3), src("a.rs", 9), src("a.rs", 0), src("gone.rs", 1)]);
        let line = |k| found.get(&(0, k)).cloned();
        assert_eq!([line(0), line(1), line(2), line(3), line(4)], [Some(Some("fn handle() {".into())), Some(Some(String::new())), Some(Some("}".into())), Some(None), Some(None)]);
        assert!(!found.contains_key(&(0, 5)), "a file that can't be read says nothing");
        let found = at(&[src(".env", 1), src("c.rs", 1)]);
        assert!(!found.contains_key(&(0, 0)), "a file named as secret isn't read");
        assert!(!found[&(0, 1)].as_ref().unwrap().contains("abcd"), "{found:?}");
        // Each at its own revision: a removed box's line is read at the merge-base, where the same line of the file says something else
        std::fs::write(d.join("a.rs"), "fn other() {\n").unwrap();
        git(&["commit", "-qam", "y"]);
        let found = cited(&d, &[((0, 0), "HEAD".into(), src("a.rs", 1)), ((1, 0), rev.clone(), src("a.rs", 1)), ((1, 1), rev.clone(), src("a.rs", 3))]);
        assert_eq!([&found[&(0, 0)], &found[&(1, 0)], &found[&(1, 1)]], [&Some("fn other() {".to_string()), &Some("fn handle() {".to_string()), &Some("}".to_string())]);
        assert_eq!([said(&None), said(&Some(String::new())), said(&Some("x".into()))], ["（その行はない）", "（空行）", "x"]);
        std::fs::remove_dir_all(&d).unwrap();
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
        // What git said comes after the colon. It names the path, which the pane's top row shows too: not a third time
        let why = file(&sub, "HEAD", "no.rs").unwrap_err();
        assert!(!why.ends_with('：') && why.matches("no.rs").count() == 1, "{why}");
        let mut hits = refs(&sub, "HEAD", "tokenize", 10);
        hits.sort();
        assert_eq!(hits, [".envoy.rs:1:tokenize", "in.rs:2:let api_token = ***", "in.rs:3:fn tokenize(x: u8) {}", "tokenizer.rs:1:tokenize"]);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
