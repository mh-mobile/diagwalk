//! `diagwalk doctor`: looks at what diagwalk needs, changing nothing, and gives the line that fixes what is missing.

use crate::text::ja;
use crate::tr;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// The versions diagwalk was tried with. Others are only shown beside them: newer ones are expected to work.
const TRIED: [(&str, &str); 3] = [("archify", "3.3.4"), ("claude", "2.1.335"), ("codex", "0.167.0")];

/// What was found, a line each, and whether nothing is missing. `agents` are where Claude Code and Codex keep their
/// settings (ask::homes), `exe` is this binary, `archify` where archify is (and its version), and `version` runs
/// `<program> --version` (None: not installed).
pub fn report(home: &Path, agents: (&Path, &Path), exe: &Path, archify: Result<(PathBuf, Option<String>), String>, version: &dyn Fn(&str) -> Option<String>) -> (String, bool) {
    let mut out = format!("diagwalk {}: {}\n", env!("CARGO_PKG_VERSION"), exe.display());
    let mut ok = true;
    let mut say = |mark: &str, what: String, fix: Option<String>| {
        ok &= mark != "NO";
        out += &format!("{mark:<3} {what}\n");
        if let Some(fix) = fix {
            out += &format!("    {}{fix}\n", tr!("直す：", "fix: "));
        }
    };
    let tried = |name: &str| TRIED.iter().find(|t| t.0 == name).map_or(String::new(), |t| if ja() { format!("（試した版は {}）", t.1) } else { format!(" (tried with {})", t.1) });
    match archify {
        Ok((path, v)) => say("ok", format!("archify {}{}{}{}", v.unwrap_or_default(), tried("archify"), tr!("：", ": "), path.display()), None),
        Err(why) => say("NO", why, None),
    }
    let node = version("node");
    let major = node.as_deref().and_then(|v| v.trim_start_matches('v').split('.').next()?.parse::<u32>().ok());
    match (node, major) {
        (Some(v), Some(18..)) => say("ok", format!("Node.js {v}"), None),
        (v, _) => say("NO", if ja() { format!("archify には Node.js 18 以上が要る（{}）", v.as_deref().unwrap_or("入っていない")) } else { format!("archify needs Node.js 18 or later ({})", v.as_deref().unwrap_or("not installed")) }, None),
    }
    let skill = skill(exe);
    let exe = shell(exe);
    for (name, program, skills, add) in [
        ("Claude Code", "claude", agents.0.join("skills"), format!("claude mcp add --scope user diagwalk -- {exe} mcp")),
        ("Codex", "codex", home.join(".agents/skills"), format!("codex mcp add diagwalk -- {exe} mcp")),
    ] {
        let Some(v) = version(program) else {
            say("--", if ja() { format!("{name}：入っていない（見ない）") } else { format!("{name}: not installed (skipped)") }, None);
            continue;
        };
        say("ok", format!("{name} {v}{}", tried(program)), None);
        // The skill: a link to (or a copy of) a folder with SKILL.md
        let link = skills.join("diagwalk");
        let to = link.canonicalize().ok().filter(|d| d.join("SKILL.md").is_file());
        match (to, &skill) {
            (Some(to), Some(s)) if s.canonicalize().is_ok_and(|s| s != to) => say("!!", if ja() { format!("{name} のスキル：{} は別の diagwalk（{}）を指している", link.display(), to.display()) } else { format!("{name} skill: {} is another diagwalk ({})", link.display(), to.display()) }, None),
            (Some(to), _) => say("ok", format!("{}{}{} → {}", name, tr!(" のスキル：", " skill: "), link.display(), to.display()), None),
            (None, _) => {
                // The folder may not be there yet (an agent that never had a skill)
                let folder = if skills.is_dir() { String::new() } else { format!("mkdir -p {} && ", shell(&skills)) };
                let fix = skill.as_ref().map(|s| format!("{folder}ln -s {} {}", shell(s), shell(&link)));
                say("NO", if ja() { format!("{name} のスキル：{} がない（/diagwalk が使えない）", link.display()) } else { format!("{name} skill: no {} (no /diagwalk)", link.display()) }, fix);
            }
        }
        let command = if program == "claude" { claude_mcp(home, agents.0) } else { codex_mcp(agents.1) };
        match command {
            // A bare name is looked for on PATH, as the agent would
            Some(c) if Path::new(&c).is_file() || crate::ask::on_path(&c) => say("ok", format!("{name}{}{c}", tr!(" の MCP：", " MCP: ")), None),
            Some(c) => say("NO", if ja() { format!("{name} の MCP：登録してある {c} がない") } else { format!("{name} MCP: {c}, registered, isn't there") }, Some(format!("{program} mcp remove{} diagwalk && {add}", if program == "claude" { " --scope user" } else { "" }))),
            None => say("NO", if ja() { format!("{name} の MCP：登録していない（エージェントが画面を見られない）") } else { format!("{name} MCP: not registered (the agent can't see the screen)") }, Some(add)),
        }
    }
    (out, ok)
}

/// The skill folder that goes with this binary: a clone's (target/release/diagwalk in it) or Homebrew's share/diagwalk.
fn skill(exe: &Path) -> Option<PathBuf> {
    let clone = exe.ancestors().nth(3).map(Path::to_path_buf);
    let brew = exe.parent().and_then(Path::parent).map(|p| p.join("share/diagwalk"));
    [clone, brew].into_iter().flatten().find(|d| d.join("SKILL.md").is_file())
}

/// The command Claude Code runs for diagwalk, registered for the user (`--scope user`: in ~/.claude.json, or in
/// CLAUDE_CONFIG_DIR when that is set).
fn claude_mcp(home: &Path, claude: &Path) -> Option<String> {
    let file = if claude == home.join(".claude") { home.join(".claude.json") } else { claude.join(".claude.json") };
    let config: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    config["mcpServers"]["diagwalk"]["command"].as_str().map(String::from)
}

/// The command Codex runs for diagwalk (`[mcp_servers.diagwalk]` in config.toml in CODEX_HOME; read line by line).
fn codex_mcp(codex: &Path) -> Option<String> {
    let config = std::fs::read_to_string(codex.join("config.toml")).ok()?;
    let mut lines = config.lines().map(str::trim).skip_while(|l| *l != "[mcp_servers.diagwalk]").skip(1).take_while(|l| !l.starts_with('['));
    let value = lines.find_map(|l| l.strip_prefix("command")?.trim_start().strip_prefix('='))?.trim();
    Some(value.trim_matches(|c| c == '"' || c == '\'').to_string())
}

/// A path as it can be pasted into a shell: quoted when it has anything but plain characters.
fn shell(p: &Path) -> String {
    let s = p.display().to_string();
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+@:,=".contains(c)) { s } else { format!("'{}'", s.replace('\'', "'\\''")) }
}

/// `<program> --version`, first line. None when it can't be run.
pub fn version(program: &str) -> Option<String> {
    let out = std::process::Command::new(program).arg("--version").output().ok().filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout).lines().next().map(|l| l.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_in_a_fix_can_be_pasted_into_a_shell() {
        for p in ["/opt/homebrew/bin/diagwalk", "/Users/a b/Application Support/x", "/tmp/it's $HOME `x` ~"] {
            let out = std::process::Command::new("sh").arg("-c").arg(format!("printf %s {}", shell(Path::new(p)))).output().unwrap();
            assert_eq!(String::from_utf8(out.stdout).unwrap(), p);
        }
        assert_eq!(shell(Path::new("/opt/homebrew/bin/diagwalk")), "/opt/homebrew/bin/diagwalk", "plain ones stay as they are");
    }

    #[test]
    fn what_is_missing_comes_with_the_line_that_fixes_it() {
        let dir = std::env::temp_dir().join(format!("diagwalk-doctor-{}", std::process::id()));
        let (home, app) = (dir.join("home"), dir.join("app"));
        std::fs::create_dir_all(app.join("target/release")).unwrap();
        std::fs::create_dir_all(home.join(".claude/skills")).unwrap();
        std::fs::write(app.join("SKILL.md"), "").unwrap();
        let exe = app.join("target/release/diagwalk");
        std::fs::write(&exe, "").unwrap();
        std::os::unix::fs::symlink(&app, home.join(".claude/skills/diagwalk")).unwrap();
        std::fs::write(home.join(".claude.json"), serde_json::json!({"mcpServers": {"diagwalk": {"command": exe}}}).to_string()).unwrap();
        let old = |p: &str| match p {
            "node" => Some("v16.0.0".to_string()),
            "claude" => Some("2.1.400 (Claude Code)".to_string()),
            "codex" => Some("codex-cli 0.170.0".to_string()),
            _ => None,
        };
        let (s, ok) = report(&home, (&home.join(".claude"), &home.join(".codex")), &exe, Err("archify isn't installed".into()), &old);
        let agents = home.join(".agents/skills/diagwalk");
        for part in [
            "NO  archify isn't installed\n".to_string(),
            "NO  archify には Node.js 18 以上が要る（v16.0.0）\n".into(),
            "ok  Claude Code 2.1.400 (Claude Code)（試した版は 2.1.335）\n".into(),
            format!("ok  Claude Code のスキル：{} → {}\n", home.join(".claude/skills/diagwalk").display(), app.canonicalize().unwrap().display()),
            format!("ok  Claude Code の MCP：{}\n", exe.display()),
            format!("NO  Codex のスキル：{} がない（/diagwalk が使えない）\n    直す：mkdir -p {} && ln -s {} {}\n", agents.display(), home.join(".agents/skills").display(), app.display(), agents.display()),
            format!("NO  Codex の MCP：登録していない（エージェントが画面を見られない）\n    直す：codex mcp add diagwalk -- {} mcp\n", exe.display()),
        ] {
            assert!(s.contains(&part), "{part}\n{s}");
        }
        assert!(!ok);
        // Fixed: nothing missing. One not installed is skipped, not missing
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/config.toml"), format!("[mcp_servers.other]\ncommand = \"/x\"\n\n[mcp_servers.diagwalk]\nargs = [\"mcp\"]\ncommand = \"{}\"\n", exe.display())).unwrap();
        std::fs::create_dir_all(home.join(".agents/skills")).unwrap();
        std::os::unix::fs::symlink(&app, &agents).unwrap();
        let new = |p: &str| (p != "claude").then(|| if p == "node" { "v22.1.0".to_string() } else { "codex-cli 0.167.0".to_string() });
        let (s, ok) = report(&home, (&home.join(".claude"), &home.join(".codex")), &exe, Ok(("/a/archify.mjs".into(), Some("3.3.4".into()))), &new);
        assert!(ok && s.contains(&format!("ok  Codex の MCP：{}\n", exe.display())) && s.contains("ok  archify 3.3.4（試した版は 3.3.4）：/a/archify.mjs\n") && s.contains("--  Claude Code：入っていない（見ない）\n"), "{s}");
        // A bare name is found on PATH; one that isn't there is missing
        std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.diagwalk]\ncommand = \"sh\"\n").unwrap();
        assert!(report(&home, (&home.join(".claude"), &home.join(".codex")), &exe, Ok(("/a".into(), None)), &new).0.contains("ok  Codex の MCP：sh\n"));
        std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.diagwalk]\ncommand = \"no-such-diagwalk\"\n").unwrap();
        assert!(report(&home, (&home.join(".claude"), &home.join(".codex")), &exe, Ok(("/a".into(), None)), &new).0.contains("NO  Codex の MCP：登録してある no-such-diagwalk がない"));
        // A command in the next table isn't diagwalk's
        std::fs::write(home.join(".codex/config.toml"), format!("[mcp_servers.diagwalk]\nargs = []\n[mcp_servers.other]\ncommand = \"{}\"\n", exe.display())).unwrap();
        assert!(report(&home, (&home.join(".claude"), &home.join(".codex")), &exe, Ok(("/a".into(), None)), &new).0.contains("NO  Codex の MCP：登録していない"));
        // A registered command that is gone, and a skill that is another diagwalk
        std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.diagwalk]\ncommand = '/gone/diagwalk'\n").unwrap();
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("SKILL.md"), "").unwrap();
        std::fs::remove_file(&agents).unwrap();
        std::os::unix::fs::symlink(&other, &agents).unwrap();
        let (s, ok) = report(&home, (&home.join(".claude"), &home.join(".codex")), &exe, Ok(("/a/archify.mjs".into(), None)), &new);
        assert!(!ok && s.contains(&format!("    直す：codex mcp remove diagwalk && codex mcp add diagwalk -- {} mcp\n", exe.display())) && s.contains("!!  Codex のスキル："), "{s}");
        // CLAUDE_CONFIG_DIR: the skill and the registration are in there
        let cfg = dir.join("cfg");
        std::fs::create_dir_all(cfg.join("skills")).unwrap();
        std::os::unix::fs::symlink(&app, cfg.join("skills/diagwalk")).unwrap();
        std::fs::rename(home.join(".claude.json"), cfg.join(".claude.json")).unwrap();
        let (s, _) = report(&home, (&cfg, &home.join(".codex")), &exe, Ok(("/a".into(), None)), &old);
        assert!(s.contains(&format!("ok  Claude Code の MCP：{}\n", exe.display())) && s.contains(&format!("ok  Claude Code のスキル：{}", cfg.join("skills/diagwalk").display())), "{s}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
