//! Makes archify's HTML, and opens it.

use crate::text::ja;
use crate::tr;
use serde_json::Value;
use std::ffi::OsString;
use std::hash::{BuildHasher, RandomState};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn missing() -> &'static str {
    tr!(
        "archify が見つからない（JSON を HTML にするのに使う）。入れるには：
  npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes
ほかの場所にあるなら、ARCHIFY に bin/archify.mjs の場所を入れる。",
        "archify isn't installed (it turns the JSON into HTML). To install it:
  npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes
If it is somewhere else, set ARCHIFY to the path of bin/archify.mjs."
    )
}

static ARCHIFY: OnceLock<Result<(PathBuf, Option<String>), String>> = OnceLock::new();

/// Where archify.mjs is. Looked for only once.
pub fn archify() -> Result<PathBuf, String> {
    ARCHIFY.get_or_init(find).clone().map(|(script, _)| script)
}

/// The installed archify version. Added as a clue when a diagram comes out broken.
pub fn version() -> Option<String> {
    ARCHIFY.get_or_init(find).as_ref().ok()?.1.clone()
}

fn find() -> Result<(PathBuf, Option<String>), String> {
    locate(std::env::var_os("ARCHIFY"), std::env::var_os("HOME"))
}

fn locate(archify: Option<OsString>, home: Option<OsString>) -> Result<(PathBuf, Option<String>), String> {
    let script = match archify {
        Some(p) => Some(PathBuf::from(p)).filter(|p| p.is_file()),
        None => {
            // An empty or relative HOME would look in the folder diagwalk was started in, and run what is there
            let home = home.map(PathBuf::from).filter(|h| h.is_absolute()).ok_or(tr!(
                "HOME が絶対パスではないので、archify を探せない。ARCHIFY に bin/archify.mjs の場所を入れる。",
                "HOME isn't an absolute path, so archify can't be looked for. Set ARCHIFY to the path of bin/archify.mjs."
            ))?;
            // The one Claude Code reads first (so drawing the diagram and making the HTML use the same version)
            [".claude/skills/archify", ".agents/skills/archify"].map(|d| home.join(d).join("bin/archify.mjs")).into_iter().find(|p| p.is_file())
        }
    }
    .ok_or(missing())?;
    let release = script.parent().and_then(Path::parent).map(|d| d.join("skill-release.json"));
    let version = release.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["version"].as_str().map(String::from));
    Ok((script, version))
}

/// Turns the JSON into HTML with archify. archify does the checks too, including whether the cited lines exist.
pub fn deliver(json: &Path, data: &Value, repo: Option<&Path>) -> Result<PathBuf, String> {
    let page = json.with_extension("html");
    if page.exists() && !std::fs::read(&page).is_ok_and(|b| String::from_utf8_lossy(&b).contains("archify-source-evidence-data")) {
        return Err(if ja() { format!("{} は archify の HTML ではない。消さないよう、止めました", page.display()) } else { format!("{} isn't archify HTML. Stopped so as not to overwrite it", page.display()) });
    }
    let kind = data["diagram_type"].as_str().filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphabetic())).ok_or(tr!("diagram_type がない", "no diagram_type"))?;
    let mut cmd = Command::new("node");
    cmd.arg(archify()?).args(["deliver", kind]).arg(json).arg(&page).arg("--no-update-notice");
    if let Some(repo) = repo {
        cmd.arg("--repo-root").arg(repo);
    }
    let out = cmd.output().map_err(|e| if ja() { format!("node を実行できません（archify には Node 18 以上が要る）：{e}") } else { format!("can't run node (archify needs Node 18 or later): {e}") })?;
    if !out.status.success() {
        let why = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
        let tail: Vec<char> = crate::text::clean(why.trim()).chars().collect();
        let tail: String = tail[tail.len().saturating_sub(1200)..].iter().collect();
        return Err(if ja() { format!("archify で HTML にできない：\n{tail}") } else { format!("archify couldn't make the HTML:\n{tail}") });
    }
    Ok(page)
}

/// If there is HTML archify made after the JSON, it isn't made again.
pub fn fresh(json: &Path, page: &Path) -> bool {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let made = std::fs::read(page).is_ok_and(|b| String::from_utf8_lossy(&b).contains("archify-source-evidence-data"));
    made && matches!((time(json), time(page)), (Some(a), Some(b)) if a < b)
}

pub fn quote(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// A page that only redirects. Because open may drop what follows # in a file:// URL.
pub fn jump(page: &Path, mark: &str) -> String {
    let url = format!("file://{}{mark}", quote(&page.to_string_lossy())).replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    format!(r#"<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0;url={url}"><a href="{url}">{}</a>"#, tr!("開く", "Open"))
}

/// Writes the jump page to a new file the browser can open. `open` returns before the browser has read
/// it, so it can't be removed then; ones older than 10 minutes are removed the next time.
fn leave(page: &Path, mark: &str) -> Result<PathBuf, String> {
    let dir = std::env::temp_dir();
    for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 600);
        if old && f.file_name().to_string_lossy().starts_with("diagwalk-open-") {
            let _ = std::fs::remove_file(f.path());
        }
    }
    // A name no one can guess, made new (not through a link put there first), that only we can read
    let file = dir.join(format!("diagwalk-open-{:016x}.html", RandomState::new().hash_one(std::time::SystemTime::now())));
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).map_err(|e| e.to_string())?;
    f.write_all(jump(page, mark).as_bytes()).map_err(|e| e.to_string())?;
    Ok(file)
}

pub fn open(page: &Path, mark: &str) -> Result<(), String> {
    let page = std::path::absolute(page).map_err(|e| e.to_string())?;
    let file = leave(&page, mark)?;
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let done = Command::new(program).arg(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if done.is_ok_and(|s| s.success()) { Ok(()) } else { Err(if ja() { format!("開けません：{}", page.display()) } else { format!("can't open {}", page.display()) }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_goes_to_the_same_state() {
        let p = jump(Path::new("/a b/図.html"), "#focus=a&reach=upstream");
        assert!(p.contains("url=file:///a%20b/%E5%9B%B3.html#focus=a&amp;reach=upstream\""), "{p}");
        assert!(!jump(Path::new("/\"><script>.html"), "").contains("<script>"));
    }

    #[test]
    fn the_jump_page_has_a_new_name_each_time_and_old_ones_go() {
        use std::os::unix::fs::PermissionsExt;
        let stale = std::env::temp_dir().join(format!("diagwalk-open-stale-{}.html", std::process::id()));
        std::fs::write(&stale, "").unwrap();
        let hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 3600);
        std::fs::File::options().write(true).open(&stale).unwrap().set_modified(hours_ago).unwrap();
        let (a, b) = (leave(Path::new("/a.html"), "").unwrap(), leave(Path::new("/b.html"), "#x").unwrap());
        assert_ne!(a, b);
        assert!(std::fs::read_to_string(&b).unwrap().contains("file:///b.html#x"));
        assert_eq!(std::fs::metadata(&a).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!stale.exists());
        for f in [a, b] {
            std::fs::remove_file(f).unwrap();
        }
    }

    #[test]
    fn a_page_is_made_again_only_after_the_json_changed() {
        let dir = std::env::temp_dir().join(format!("diagwalk-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (json, page) = (dir.join("x.json"), dir.join("x.html"));
        let write = |p: &Path, s: &str| {
            std::fs::write(p, s).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        write(&json, "{}");
        assert!(!fresh(&json, &page));
        write(&page, "archify-source-evidence-data");
        assert!(fresh(&json, &page));
        write(&json, "{ }");
        assert!(!fresh(&json, &page));
        write(&page, "<p>mine</p>");
        assert!(!fresh(&json, &page));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn archify_isnt_looked_for_in_the_folder_diagwalk_was_started_in() {
        // Tests run in the crate's folder: a relative HOME would find this script
        let dir = format!("target/home-{}", std::process::id());
        let script = Path::new(&dir).join(".claude/skills/archify/bin/archify.mjs");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "").unwrap();
        for home in [Some(""), Some(dir.as_str()), None] {
            assert!(locate(None, home.map(OsString::from)).unwrap_err().contains("HOME"), "{home:?}");
        }
        let home = std::path::absolute(&dir).unwrap();
        assert_eq!(locate(None, Some(home.clone().into())).unwrap().0, home.join(".claude/skills/archify/bin/archify.mjs"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_page_that_isnt_archifys_is_kept() {
        let dir = std::env::temp_dir().join(format!("diagwalk-page-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.html"), "<p>mine</p>").unwrap();
        let e = deliver(&dir.join("x.json"), &serde_json::json!({"diagram_type": "sequence"}), None).unwrap_err();
        assert!(e.contains("消さない"), "{e}");
        assert_eq!(std::fs::read_to_string(dir.join("x.html")).unwrap(), "<p>mine</p>");
        for bad in [serde_json::json!({}), serde_json::json!({"diagram_type": "../x"}), serde_json::json!({"diagram_type": "--help"})] {
            assert!(deliver(&dir.join("y.json"), &bad, None).unwrap_err().contains("diagram_type"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
