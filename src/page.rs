//! archify の HTML を作る、開く。

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// 試した archify の版。HTML の属性に頼っているので、版が変わると崩れうる。
const TRIED: &str = "3.3.";
const MISSING: &str = "archify が見つからない（JSON を HTML にするのに使う）。入れるには：
  npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes
ほかの場所にあるなら、ARCHIFY に bin/archify.mjs の場所を入れる。";

static ARCHIFY: OnceLock<Result<(PathBuf, Option<String>), String>> = OnceLock::new();

/// archify.mjs の場所。探すのは一度だけ。
fn archify() -> Result<PathBuf, String> {
    ARCHIFY.get_or_init(find).clone().map(|(script, _)| script)
}

/// archify を使ったときだけ、版の知らせ。
pub fn warning() -> Option<String> {
    ARCHIFY.get()?.as_ref().ok()?.1.clone()
}

fn find() -> Result<(PathBuf, Option<String>), String> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let script = match std::env::var_os("ARCHIFY") {
        Some(p) => Some(PathBuf::from(p)).filter(|p| p.is_file()),
        None => [".agents/skills/archify", ".claude/skills/archify"].map(|d| home.join(d).join("bin/archify.mjs")).into_iter().find(|p| p.is_file()),
    }
    .ok_or(MISSING)?;
    let release = script.parent().and_then(Path::parent).map(|d| d.join("skill-release.json"));
    let version = release.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v["version"].as_str().map(String::from));
    Ok((script, heed(version.as_deref())))
}

fn heed(version: Option<&str>) -> Option<String> {
    let tried = TRIED.trim_end_matches('.');
    match version {
        Some(v) if v.starts_with(TRIED) => None,
        Some(v) => Some(format!("archify {v} では試していない（試したのは {tried}）。図が崩れていたら、そのせいかもしれない")),
        None => Some(format!("archify の版が分からない（試したのは {tried}）。図が崩れていたら、そのせいかもしれない")),
    }
}

/// JSON を archify で HTML にする。検査も、根拠の行があるかの確認も、archify がする。
pub fn deliver(json: &Path, data: &Value, repo: Option<&Path>) -> Result<PathBuf, String> {
    let page = json.with_extension("html");
    if page.exists() && !std::fs::read(&page).is_ok_and(|b| String::from_utf8_lossy(&b).contains("archify-source-evidence-data")) {
        return Err(format!("{} は archify の HTML ではない。消さないよう、止めました", page.display()));
    }
    let kind = data["diagram_type"].as_str().filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphabetic())).ok_or("diagram_type がない")?;
    let mut cmd = Command::new("node");
    cmd.arg(archify()?).args(["deliver", kind]).arg(json).arg(&page).arg("--no-update-notice");
    if let Some(repo) = repo {
        cmd.arg("--repo-root").arg(repo);
    }
    let out = cmd.output().map_err(|e| format!("node を実行できません（archify には Node 18 以上が要る）：{e}"))?;
    if !out.status.success() {
        let why = format!("{}{}", String::from_utf8_lossy(&out.stderr), String::from_utf8_lossy(&out.stdout));
        let tail: Vec<char> = crate::text::clean(why.trim()).chars().collect();
        return Err(format!("archify で HTML にできない：\n{}", tail[tail.len().saturating_sub(1200)..].iter().collect::<String>()));
    }
    Ok(page)
}

/// JSON より後に archify が作った HTML があれば、作り直さない。
pub fn fresh(json: &Path, page: &Path) -> bool {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let made = std::fs::read(page).is_ok_and(|b| String::from_utf8_lossy(&b).contains("archify-source-evidence-data"));
    made && matches!((time(json), time(page)), (Some(a), Some(b)) if a < b)
}

pub fn quote(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// 移るだけのページ。open は file:// の # から後ろを落とすことがあるため。
pub fn jump(page: &Path, mark: &str) -> String {
    let url = format!("file://{}{mark}", quote(&page.to_string_lossy())).replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
    format!(r#"<!doctype html><meta charset="utf-8"><meta http-equiv="refresh" content="0;url={url}"><a href="{url}">開く</a>"#)
}

pub fn open(page: &Path, mark: &str) -> Result<(), String> {
    let page = std::path::absolute(page).map_err(|e| e.to_string())?;
    let dir = std::env::temp_dir().join(format!("diagwalk-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join("open.html");
    std::fs::write(&file, jump(&page, mark)).map_err(|e| e.to_string())?;
    let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let done = Command::new(program).arg(&file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    if done.is_ok_and(|s| s.success()) { Ok(()) } else { Err(format!("開けません：{}", page.display())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_untried_archify_is_told() {
        assert_eq!(heed(Some("3.3.3")), None);
        assert!(heed(Some("3.4.0")).unwrap().contains("3.4.0"));
        assert!(heed(Some("33.0.0")).is_some());
        assert!(heed(None).unwrap().contains("分からない"));
    }

    #[test]
    fn the_page_goes_to_the_same_state() {
        let p = jump(Path::new("/a b/図.html"), "#focus=a&reach=upstream");
        assert!(p.contains("url=file:///a%20b/%E5%9B%B3.html#focus=a&amp;reach=upstream\""), "{p}");
        assert!(!jump(Path::new("/\"><script>.html"), "").contains("<script>"));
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
