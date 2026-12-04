//! Passes a question to the agent that made the diagram (Claude Code or Codex) and receives the answer in the order it arrives.
//! The user's own settings (MCP, hooks, notifications) aren't loaded.
//!
//! - Claude: normally no tools. For a deep question, only Read, Grep and Glob, and only inside the working folder.
//!   If there is the conversation that made the diagram, it is copied with `--resume --fork-session` and continued
//!   (nothing is written to the original, and the copy isn't kept).
//! - Codex: its tools can't be removed, so it runs in a read-only sandbox (it can't write, but it can read anywhere).
//!   If there is the conversation that made the diagram, it is copied with `exec fork` and continued (`--ephemeral` keeps no copy).

use crate::tr;
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

pub enum Piece {
    /// More of the answer (Claude's arrives bit by bit)
    Text(String),
    /// The whole answer. Replaces what arrived before (Codex's arrives all at once)
    Whole(String),
    /// A tool was used (on a deep question). What is being read
    Reading(String),
    Done,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
        }
    }

    /// Which of the two holds that conversation's record. Without one, it can't be copied.
    pub fn of(session: &str) -> Option<Agent> {
        let (claude, codex) = homes(&env);
        Agent::found(&claude, &codex, session)
    }

    /// Claude: projects/<place>/<id>.jsonl; Codex: sessions/<year>/<month>/<day>/rollout-<time>-<id>.jsonl.
    fn found(claude: &Path, codex: &Path, session: &str) -> Option<Agent> {
        let mine = std::fs::read_dir(claude.join("projects")).into_iter().flatten().flatten().any(|d| d.path().join(format!("{session}.jsonl")).is_file());
        if mine {
            Some(Agent::Claude)
        } else if has(&codex.join("sessions"), &format!("-{session}.jsonl")) {
            Some(Agent::Codex)
        } else {
            None
        }
    }

    /// When the conversation isn't known: DIAGWALK_AGENT, else whichever is installed (claude first).
    pub fn guess() -> Agent {
        match std::env::var("DIAGWALK_AGENT").as_deref() {
            Ok("codex") => Agent::Codex,
            Ok("claude") => Agent::Claude,
            _ if !on_path("claude") && on_path("codex") => Agent::Codex,
            _ => Agent::Claude,
        }
    }
}

/// Whether a file ending with that name is anywhere below (Codex puts them in date folders).
fn has(dir: &Path, end: &str) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| {
        let p = e.path();
        if p.is_dir() { has(&p, end) } else { p.to_string_lossy().ends_with(end) }
    })
}

/// An environment variable; empty counts as unset.
fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.is_empty())
}

/// Where Claude Code (CLAUDE_CONFIG_DIR) and Codex (CODEX_HOME) keep their conversations.
pub fn homes(var: &dyn Fn(&str) -> Option<String>) -> (PathBuf, PathBuf) {
    let home = PathBuf::from(var("HOME").unwrap_or_default());
    let claude = var("CLAUDE_CONFIG_DIR").map_or(home.join(".claude"), PathBuf::from);
    let codex = var("CODEX_HOME").map_or(home.join(".codex"), PathBuf::from);
    (claude, codex)
}

pub fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

pub struct Asking {
    pub rx: Receiver<Piece>,
    child: Option<Arc<Mutex<Child>>>,
}

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

impl Drop for Asking {
    /// If closed while waiting, stop the agent and everything it started (its tools and shells share its process group).
    fn drop(&mut self) {
        if let Some(Ok(mut c)) = self.child.as_ref().map(|c| c.lock()) {
            // The pid can't be reused before wait(), so this group is still the agent's. 9 = SIGKILL.
            unsafe { kill(-(c.id() as i32), 9) };
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Takes the next piece of the answer from one line of JSON. Both Claude (stream-json) and Codex (exec --json).
fn piece(line: &str) -> Option<Piece> {
    let v: Value = serde_json::from_str(line).ok()?;
    let item = &v["item"];
    match v["type"].as_str()? {
        // Claude
        "stream_event" if v["event"]["delta"]["type"] == "text_delta" => Some(Piece::Text(v["event"]["delta"]["text"].as_str()?.into())),
        "result" if v["is_error"] == true => Some(Piece::Failed(v["result"].as_str().unwrap_or(tr!("claude が失敗しました", "claude failed")).into())),
        "result" => Some(Piece::Done),
        "assistant" => v["message"]["content"].as_array()?.iter().find(|c| c["type"] == "tool_use").map(|c| {
            let i = &c["input"];
            let what = [&i["file_path"], &i["pattern"], &i["path"]].into_iter().find_map(|s| s.as_str()).unwrap_or("");
            Piece::Reading(format!("{} {what}", c["name"].as_str().unwrap_or("")))
        }),
        // Codex
        "item.completed" if item["type"] == "agent_message" => Some(Piece::Whole(item["text"].as_str()?.into())),
        "item.started" if item["type"] == "command_execution" => {
            let command = item["command"].as_str()?;
            // Only the command inside "/bin/zsh -lc 'cat a.rs'"
            Some(Piece::Reading(command.split_once(" -lc ").map_or(command, |c| c.1.trim_matches('\'')).into()))
        }
        "turn.completed" => Some(Piece::Done),
        "turn.failed" => Some(Piece::Failed(v["error"]["message"].as_str().unwrap_or(tr!("codex が失敗しました", "codex failed")).into())),
        "error" => Some(Piece::Failed(v["message"].as_str().unwrap_or(tr!("codex が失敗しました", "codex failed")).into())),
        _ => None,
    }
}

/// How to answer. No fixed counts; fit the question (other tools do the same, as do Claude Code 2.0 and newer Codex versions).
/// The answer comes in the first sentence so the point gets across even if reading stops partway.
/// 60 characters is the guideline from the Japanese official-writing guide ("Koyobun sakusei no kangaekata").
/// For "where", the guideline alone gave 4 to 5 sentences (callers and caveats got added). Showing one example stops it at 1 sentence (all 3 tries).
/// In English, about 20 words instead of 60 characters.
pub fn how() -> &'static str {
    tr!(
        "最初の 1 文で、問いに直接答える。「どこ」「どれ」「はい・いいえ」の問いは、その 1 文で終える\
         （例：問「X はどこで定義されてる？」→ 答「a/b.rs:10 で定義されています。」）。\
         聞かれていないこと（呼び出し元、見えていない部分の断り書きなど）は足さない。「なぜ」「どう動く」は 3〜5 文まで。詳しくと頼まれたら長くてよい。\
         1 文に 1 つのことを、60 字くらいまでで書く。箇条書きにせず、文で書く。",
        "Answer the question directly in the first sentence. For \"where\", \"which\" and yes/no questions, stop after that one sentence \
         (e.g. Q \"Where is X defined?\" → A \"It is defined at a/b.rs:10.\"). \
         Don't add what wasn't asked (callers, caveats about parts you can't see). For \"why\" and \"how does it work\", use 3 to 5 sentences. If asked for detail, it can be longer. \
         Put one point in each sentence, about 20 words per sentence. Write prose, not bullet lists."
    )
}

/// For a deep question: the folder it may read, and the conversation to copy.
pub struct Deep {
    pub dir: Option<PathBuf>,
    pub session: Option<String>,
}

/// Codex tools not needed to answer (the user's MCP, browser, screen control, web, images, goals, other agents) are removed.
const CODEX: &[&str] = &[
    "--json", "--ephemeral", "--skip-git-repo-check", "--ignore-user-config", "--ignore-rules",
    "--disable", "browser_use", "--disable", "computer_use", "--disable", "apps", "--disable", "in_app_browser",
    "--disable", "multi_agent", "--disable", "goals", "--disable", "image_generation", "--disable", "skill_search",
    "-c", "web_search=\"disabled\"", "-c", "sandbox_mode=\"read-only\"", "-c", "model_reasoning_effort=\"low\"",
];

fn command(agent: Agent, deep: Option<Deep>, var: &dyn Fn(&str) -> Option<String>) -> Command {
    // DIAGWALK_CLAUDE_MODEL or DIAGWALK_CODEX_MODEL, else DIAGWALK_MODEL for either
    let model = var(&format!("DIAGWALK_{}_MODEL", agent.name().to_uppercase())).or_else(|| var("DIAGWALK_MODEL"));
    match agent {
        Agent::Claude => {
            let mut cmd = Command::new(var("DIAGWALK_CLAUDE").unwrap_or("claude".into()));
            cmd.arg("-p");
            if let Some(d) = &deep {
                // How to answer goes in the system prompt too. Only in the question, it ended up far behind the code read, and wasn't followed
                cmd.args(["--effort", "low", "--append-system-prompt", how()]);
                if let Some(s) = &d.session {
                    cmd.args(["--resume", s, "--fork-session"]);
                }
            }
            match deep.and_then(|d| d.dir) {
                // Without a working folder, no tools are given (so it doesn't read the temp folder)
                // --tools "" leaves MCP tools in (claude's own connectors), so those are refused by name
                None => cmd.args(["--tools", "", "--disallowedTools", "mcp__*"]).current_dir(std::env::temp_dir()),
                // Tools not allowed are refused without asking (dontAsk). Nothing outside the working folder can be read either
                // The setting also blocks reads outside it explicitly (Claude Code 2.1.257+; older ones rely on dontAsk)
                Some(dir) => {
                    let tools = ["--tools", "Read,Grep,Glob", "--disallowedTools", "mcp__*", "--permission-mode", "dontAsk"];
                    let settings = r#"{"disableAllHooks": true, "permissions": {"blockReadsOutsideWorkingDirectories": true}}"#;
                    cmd.args(tools).args(["--settings", settings]).current_dir(dir)
                }
            };
            let model = model.unwrap_or("sonnet".into());
            cmd.args(["--strict-mcp-config", "--setting-sources", "", "--disable-slash-commands", "--no-session-persistence"])
                .args(["--output-format", "stream-json", "--include-partial-messages", "--verbose", "--model", &model]);
            cmd
        }
        Agent::Codex => {
            let mut cmd = Command::new(var("DIAGWALK_CODEX").unwrap_or("codex".into()));
            cmd.arg("exec");
            if let Some(s) = deep.as_ref().and_then(|d| d.session.as_ref()) {
                cmd.args(["fork", s]);
            }
            cmd.arg("-").args(CODEX);
            // The default is Codex's default model (the user's settings aren't read)
            if let Some(m) = model {
                cmd.args(["-m", &m]);
            }
            cmd.current_dir(deep.and_then(|d| d.dir).unwrap_or(std::env::temp_dir()));
            cmd
        }
    }
}

pub fn ask(prompt: String, agent: Agent, deep: Option<Deep>) -> Asking {
    start(command(agent, deep, &env), prompt, agent)
}

fn start(mut cmd: Command, prompt: String, agent: Agent) -> Asking {
    let (tx, rx) = channel();
    let child = cmd.process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Piece::Failed(if crate::text::ja() { format!("{} を実行できません：{e}", agent.name()) } else { format!("can't run {}: {e}", agent.name()) }));
            return Asking { rx, child: None };
        }
    };
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    // Drain stderr all along, or an agent that writes a lot there blocks on the full pipe. Keep the end for the error.
    let tail = std::thread::spawn(move || {
        let (mut last, mut buf) = (Vec::new(), [0; 4096]);
        if let Some(mut e) = stderr {
            while let Ok(n @ 1..) = e.read(&mut buf) {
                last.extend_from_slice(&buf[..n]);
                last.drain(..last.len().saturating_sub(2000));
            }
        }
        String::from_utf8_lossy(&last).trim().to_string()
    });
    std::thread::spawn(move || {
        if let Some(mut s) = stdin {
            let _ = s.write_all(prompt.as_bytes());
        }
        let mut over = false;
        for line in BufReader::new(stdout.into_iter().next().expect("piped")).lines().map_while(Result::ok) {
            if let Some(p) = piece(&line) {
                over |= matches!(p, Piece::Done | Piece::Failed(_));
                if tx.send(p).is_err() {
                    return;
                }
            }
        }
        if !over {
            let why = tail.join().unwrap_or_default();
            let _ = tx.send(Piece::Failed(format!("{}{why}", tr!("答えを得られませんでした。", "No answer came. "))));
        }
    });
    Asking { rx, child: Some(Arc::new(Mutex::new(child))) }
}

/// A question whose answer never comes.
#[cfg(test)]
pub fn never() -> Asking {
    Asking { rx: channel().1, child: None }
}

/// A question that gets a fixed answer.
#[cfg(test)]
pub fn given(pieces: Vec<Piece>) -> Asking {
    let (tx, rx) = channel();
    pieces.into_iter().for_each(|p| tx.send(p).unwrap());
    Asking { rx, child: None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_taken_piece_by_piece() {
        let text = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"こ"}}}"#;
        assert!(matches!(piece(text), Some(Piece::Text(t)) if t == "こ"));
        assert!(matches!(piece(r#"{"type":"result","is_error":false,"result":"x"}"#), Some(Piece::Done)));
        assert!(matches!(piece(r#"{"type":"result","is_error":true,"result":"だめ"}"#), Some(Piece::Failed(t)) if t == "だめ"));
        let read = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"見ます"},{"type":"tool_use","name":"Read","input":{"file_path":"/r/a.rs"}}]}}"#;
        assert!(matches!(piece(read), Some(Piece::Reading(t)) if t == "Read /r/a.rs"));
        for other in ["", "not json", r#"{"type":"system"}"#, r#"{"type":"assistant","message":{}}"#, r#"{"type":"stream_event","event":{"type":"message_stop"}}"#] {
            assert!(piece(other).is_none(), "{other}");
        }
    }

    #[test]
    fn the_agent_is_the_one_that_kept_the_conversation() {
        let d = std::env::temp_dir().join(format!("diagwalk-agent-{}", std::process::id()));
        let (claude, codex) = (d.join("claude"), d.join("codex"));
        std::fs::create_dir_all(claude.join("projects/-r")).unwrap();
        std::fs::create_dir_all(codex.join("sessions/2026/12/02")).unwrap();
        std::fs::write(claude.join("projects/-r/aaa.jsonl"), "").unwrap();
        std::fs::write(codex.join("sessions/2026/12/02/rollout-2026-12-02T23-01-58-bbb.jsonl"), "").unwrap();
        assert_eq!(Agent::found(&claude, &codex, "aaa"), Some(Agent::Claude));
        assert_eq!(Agent::found(&claude, &codex, "bbb"), Some(Agent::Codex));
        assert_eq!(Agent::found(&claude, &codex, "ccc"), None);
        assert_eq!(Agent::found(&claude, &codex, "b"), None, "the end of an id alone doesn't match");
        std::fs::remove_dir_all(&d).unwrap();
    }

    fn vars(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string())
    }

    fn args(c: &Command) -> String {
        c.get_args().map(|a| format!("<{}>", a.to_string_lossy())).collect()
    }

    #[test]
    fn claude_conversations_are_looked_for_in_claude_config_dir() {
        assert_eq!(homes(&vars(&[("HOME", "/h")])), ("/h/.claude".into(), "/h/.codex".into()));
        assert_eq!(homes(&vars(&[("HOME", "/h"), ("CLAUDE_CONFIG_DIR", "/c"), ("CODEX_HOME", "/x")])), ("/c".into(), "/x".into()));
    }

    #[test]
    fn each_agent_has_its_own_model_setting() {
        let model = |agent, v: &'static [(&'static str, &'static str)]| {
            let a = args(&command(agent, None, &vars(v)));
            a.split_once(if agent == Agent::Claude { "<--model><" } else { "<-m><" }).map(|m| m.1.split('>').next().unwrap().to_string())
        };
        assert_eq!(model(Agent::Claude, &[]).as_deref(), Some("sonnet"));
        assert_eq!(model(Agent::Codex, &[]), None);
        let both: &[_] = &[("DIAGWALK_MODEL", "opus"), ("DIAGWALK_CODEX_MODEL", "gpt-5")];
        assert_eq!((model(Agent::Claude, both).as_deref(), model(Agent::Codex, both).as_deref()), (Some("opus"), Some("gpt-5")));
        let claude: &[_] = &[("DIAGWALK_MODEL", "opus"), ("DIAGWALK_CLAUDE_MODEL", "haiku")];
        assert_eq!((model(Agent::Claude, claude).as_deref(), model(Agent::Codex, claude).as_deref()), (Some("haiku"), Some("opus")));
    }

    #[test]
    fn claude_gets_no_mcp_tools_and_cant_read_outside_the_repo() {
        let plain = args(&command(Agent::Claude, None, &vars(&[])));
        let deep = args(&command(Agent::Claude, Some(Deep { dir: Some(std::env::temp_dir()), session: Some("s".into()) }), &vars(&[])));
        for lock in ["<--strict-mcp-config>", "<--setting-sources><>", "<--disable-slash-commands>", "<--no-session-persistence>", "<--disallowedTools><mcp__*>"] {
            assert!(plain.contains(lock) && deep.contains(lock), "{lock}\n{plain}\n{deep}");
        }
        assert!(plain.contains("<--tools><>"), "{plain}");
        assert!(deep.contains("<--tools><Read,Grep,Glob>") && deep.contains("<--permission-mode><dontAsk>"), "{deep}");
        let settings: Value = serde_json::from_str(deep.split_once("<--settings><").unwrap().1.split('>').next().unwrap()).unwrap();
        assert_eq!(settings["disableAllHooks"], true);
        assert_eq!(settings["permissions"]["blockReadsOutsideWorkingDirectories"], true);
    }

    fn sh(script: &str) -> Asking {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", script]);
        start(cmd, "question".into(), Agent::Claude)
    }

    #[test]
    fn an_agent_that_writes_a_lot_to_stderr_still_answers() {
        let a = sh(r#"cat >/dev/null; head -c 300000 /dev/zero | tr '\0' x >&2; echo '{"type":"result","is_error":false}'"#);
        assert!(matches!(a.rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(Piece::Done)));
    }

    #[test]
    fn a_failure_shows_the_end_of_stderr() {
        let a = sh("cat >/dev/null; i=0; while [ $i -lt 200 ]; do echo noise noise noise >&2; i=$((i+1)); done; echo 'the real error' >&2; exit 1");
        assert!(matches!(a.rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(Piece::Failed(t)) if t.ends_with("the real error")));
    }

    #[test]
    fn closing_a_waiting_question_stops_what_the_agent_started() {
        let file = std::env::temp_dir().join(format!("diagwalk-group-{}", std::process::id()));
        let a = sh(&format!("cat >/dev/null; sleep 30 & echo $! > '{}'; wait", file.display()));
        let started = std::time::Instant::now();
        let pid = loop {
            if let Some(p) = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<i32>().ok()) {
                break p;
            }
            assert!(started.elapsed().as_secs() < 10, "the agent didn't start");
            std::thread::sleep(std::time::Duration::from_millis(20));
        };
        drop(a);
        let _ = std::fs::remove_file(&file);
        // The orphan is reaped by init a moment later
        let gone = (0..150).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            unsafe { kill(pid, 0) != 0 }
        });
        if !gone {
            unsafe { kill(pid, 9) };
        }
        assert!(gone, "the agent's child {pid} is still running");
    }

    /// Lines codex exec --json actually printed (2026-12-02, codex-cli 0.167.0).
    #[test]
    fn a_codex_answer_comes_whole() {
        let lines = [
            r#"{"type":"thread.started","thread_id":"01a2370f-e18c-72c0-aa64-19fb1182c3a8"}"#,
            r#"{"type":"turn.started"}"#,
            r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"シェルで確認します。\n"}}"#,
            r#"{"type":"item.started","item":{"id":"item_1","type":"command_execution","command":"/bin/zsh -lc 'cat ./inside.txt'","status":"in_progress"}}"#,
            r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"/bin/zsh -lc 'cat ./inside.txt'","exit_code":0,"status":"completed"}}"#,
            r#"{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"答え。"}}"#,
            r#"{"type":"turn.completed","usage":{"input_tokens":1}}"#,
        ];
        let got: Vec<String> = lines
            .iter()
            .filter_map(|l| piece(l))
            .map(|p| match p {
                Piece::Whole(t) => format!("whole {t}"),
                Piece::Reading(t) => format!("reading {t}"),
                Piece::Done => "done".into(),
                Piece::Text(t) | Piece::Failed(t) => format!("other {t}"),
            })
            .collect();
        assert_eq!(got, ["whole シェルで確認します。\n", "reading cat ./inside.txt", "whole 答え。", "done"]);
        assert!(matches!(piece(r#"{"type":"turn.failed","error":{"message":"だめ"}}"#), Some(Piece::Failed(t)) if t == "だめ"));
    }
}
