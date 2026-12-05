//! Sends the diagram's archify HTML to ArtiTail (an artifact viewer on a tailnet), with `P`. Only when its URL is given (see where_to).

use crate::text::ja;
use crate::tr;
use serde_json::Value;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

/// Sends the page, as a new version of the artifact sent before (its id is kept beside the diagram). Says where it is.
pub fn send(page: &Path, title: &str) -> Result<String, String> {
    let base = where_to().ok_or(tr!(
        "ArtiTail の URL がない。~/.diagwalk/artitail-url に書くか、ARTITAIL_URL に入れる",
        "no ArtiTail URL: write it in ~/.diagwalk/artitail-url, or set ARTITAIL_URL"
    ))?;
    let url = endpoint(&base)?;
    // Only archify's HTML: not one half written while archify makes it again
    if !std::fs::read(page).is_ok_and(|b| String::from_utf8_lossy(&b).contains("archify-source-evidence-data")) {
        return Err(tr!("送れる archify の HTML がない（作り直している途中なら、少し待ってもう一度）", "no archify HTML to send (if it is being made again, try again shortly)").into());
    }
    let title = if title.trim().is_empty() { page.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { title.to_string() };
    let memo = page.with_extension("artitail");
    let known = std::fs::read_to_string(&memo).ok().map(|s| s.trim().to_string()).filter(|s| artifact_id(s));
    let mut out = post(&url, &title, known.as_deref(), page)?;
    // Deleted in ArtiTail: a new artifact. Only ArtiTail's own "not found" (a wrong URL's 404 says something else)
    if known.is_some() && gone(&out) {
        out = post(&url, &title, None, page)?;
    }
    let (id, version, view) = reply(&out)?;
    if crate::ours(&memo, artifact_id) {
        let _ = std::fs::write(&memo, &id);
    }
    Ok(if ja() { format!("ArtiTail に送りました（v{version}、クリックで開く）：{view}") } else { format!("Sent to ArtiTail (v{version}, click to open): {view}") })
}

/// The web link in what was said, if any. The terminal can't follow it: diagwalk takes the clicks, and it is wrapped.
pub fn link(said: &str) -> Option<&str> {
    said.split_whitespace().chain(said.split('：')).map(str::trim).find(|w| (w.starts_with("https://") || w.starts_with("http://")) && !w.contains(char::is_whitespace))
}

pub fn open(url: &str) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let done = Command::new(program).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if done.is_ok_and(|s| s.success()) { Ok(()) } else { Err(if ja() { format!("開けません：{url}") } else { format!("can't open {url}") }) }
}

/// ARTITAIL_URL, else the first line of ~/.diagwalk/artitail-url. The file too, as diagwalk opens in a pane
/// tmux, Rex or Ghostty starts, which doesn't get what was exported in the agent's shell.
fn where_to() -> Option<String> {
    let file = || {
        let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
        // A relative HOME would read a file in the folder diagwalk was started in
        if !home.is_absolute() {
            return None;
        }
        let s = std::fs::read_to_string(home.join(".diagwalk/artitail-url")).ok()?;
        s.lines().next().map(str::to_string)
    };
    std::env::var("ARTITAIL_URL").ok().or_else(file).filter(|s| !s.trim().is_empty())
}

/// ArtiTail's ids: 12 lowercase hex digits.
fn artifact_id(s: &str) -> bool {
    s.len() == 12 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn endpoint(base: &str) -> Result<String, String> {
    let base = base.trim().trim_end_matches('/');
    let ok = (base.starts_with("https://") || base.starts_with("http://")) && !base.chars().any(|c| c.is_whitespace() || c.is_control());
    if ok { Ok(format!("{base}/api/artifacts")) } else { Err(tr!("ArtiTail の URL は https:// か http:// で始める", "the ArtiTail URL must start with https:// or http://").into()) }
}

/// curl's arguments. -q first: no ~/.curlrc. No proxy: the page (with the cited code) goes only to ArtiTail.
/// Text goes with --form-string, as -F would read a file for a value starting with @ or <.
fn args(url: &str, title: &str, id: Option<&str>) -> Vec<OsString> {
    let mut a: Vec<OsString> = ["-q", "-sS", "--noproxy", "*", "--proto", "=http,https", "--connect-timeout", "5", "--max-time", "120", "-w", "\n%{http_code}"].map(OsString::from).into();
    a.extend(["--form-string".into(), format!("title={title}").into(), "--form-string".into(), "tags=diagwalk".into()]);
    if let Some(id) = id {
        a.extend(["--form-string".into(), format!("id={id}").into()]);
    }
    // The page comes on stdin, so its path needs no quoting
    a.extend(["-F".into(), "file=@-;filename=index.html;type=text/html".into(), url.into()]);
    a
}

/// ArtiTail's status and body.
fn post(url: &str, title: &str, id: Option<&str>, page: &Path) -> Result<(u16, String), String> {
    let file = std::fs::File::open(page).map_err(|e| e.to_string())?;
    let out = Command::new("curl").args(args(url, title, id)).stdin(Stdio::from(file)).output().map_err(|e| if ja() { format!("curl を実行できない：{e}") } else { format!("can't run curl: {e}") })?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, code) = text.rsplit_once('\n').unwrap_or(("", &text));
    match code.trim().parse::<u16>() {
        Ok(code) if code != 0 => Ok((code, body.to_string())),
        _ => {
            let why = crate::text::clean(String::from_utf8_lossy(&out.stderr).trim());
            Err(if ja() { format!("ArtiTail に届かない（Tailscale はつながっている？）：{why}") } else { format!("can't reach ArtiTail (is Tailscale on?): {why}") })
        }
    }
}

fn gone(out: &(u16, String)) -> bool {
    out.0 == 404 && out.1.trim() == "not found"
}

/// The id, version and viewer URL of what ArtiTail stored.
fn reply(out: &(u16, String)) -> Result<(String, u64, String), String> {
    let (code, body) = out;
    if !(200..300).contains(code) {
        let why: String = crate::text::clean(body.trim()).chars().take(200).collect();
        return Err(if ja() { format!("ArtiTail が受け付けない（{code}）：{why}") } else { format!("ArtiTail refused it ({code}): {why}") });
    }
    let v: Value = serde_json::from_str(body).unwrap_or_default();
    let a = &v["artifact"];
    match (a["id"].as_str().filter(|s| artifact_id(s)), a["version"].as_u64(), v["view_url"].as_str()) {
        (Some(id), Some(version), Some(view)) => Ok((id.to_string(), version, crate::text::clean(view))),
        _ => Err(tr!("ArtiTail の答えが読めない", "can't read ArtiTail's answer").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_checks_the_url() {
        assert_eq!(endpoint(" https://a.ts.net/ ").unwrap(), "https://a.ts.net/api/artifacts");
        assert_eq!(endpoint("http://localhost:8080").unwrap(), "http://localhost:8080/api/artifacts");
        for bad in ["", "a.ts.net", "file:///etc/passwd", "https://a b", "https://a\n-K/x"] {
            assert!(endpoint(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn text_is_never_read_as_a_file() {
        let a: Vec<String> = args("https://a/api/artifacts", "@/etc/passwd", Some("0123456789ab")).iter().map(|s| s.to_string_lossy().into_owned()).collect();
        assert_eq!(a[0], "-q", "~/.curlrc is not read");
        let at = |s: &str| a.iter().position(|x| x == s).unwrap();
        assert_eq!(a[at("title=@/etc/passwd") - 1], "--form-string");
        assert_eq!(a[at("id=0123456789ab") - 1], "--form-string");
        assert_eq!(a[at("tags=diagwalk") - 1], "--form-string");
        assert_eq!(a.iter().filter(|x| *x == "-F").count(), 1, "only the page, from stdin");
        assert_eq!(a[at("file=@-;filename=index.html;type=text/html") - 1], "-F");
        assert_eq!(a[at("--noproxy") + 1], "*");
        assert_eq!(a.last().unwrap(), "https://a/api/artifacts");
        assert!(!args("u", "t", None).iter().any(|s| s.to_string_lossy().starts_with("id=")));
    }

    #[test]
    fn reads_what_artitail_says() {
        let ok = r#"{"artifact":{"id":"0123456789ab","version":3},"view_url":"https://a/#0123456789ab"}"#;
        assert_eq!(reply(&(200, ok.into())).unwrap(), ("0123456789ab".into(), 3, "https://a/#0123456789ab".into()));
        assert!(reply(&(200, ok.replace("0123456789ab\",", "../x\","))).is_err());
        assert!(reply(&(200, "<html>".into())).is_err());
        assert!(reply(&(400, "no files".into())).is_err());
        assert!(gone(&(404, "not found\n".into())));
        assert!(!gone(&(404, "404 page not found\n".into())), "a wrong URL doesn't make a new artifact");
        assert!(!gone(&(400, "not found".into())));
    }

    #[test]
    fn finds_the_link() {
        assert_eq!(link("ArtiTail に送りました（v1、クリックで開く）：https://a.ts.net/#0123456789ab"), Some("https://a.ts.net/#0123456789ab"));
        assert_eq!(link("Sent to ArtiTail (v1, click to open): http://localhost:8080/#0123456789ab"), Some("http://localhost:8080/#0123456789ab"));
        assert_eq!(link("ArtiTail に届かない：curl: (7) file:///x"), None);
        assert_eq!(link(""), None);
    }

    #[test]
    fn ids() {
        assert!(artifact_id("0123456789ab"));
        for bad in ["0123456789AB", "0123456789a", "0123456789abc", "../../etc/pa", ""] {
            assert!(!artifact_id(bad), "{bad}");
        }
    }
}
