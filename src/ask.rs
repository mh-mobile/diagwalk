//! 質問を `claude -p` に渡し、答えを届いた順に受け取る。設定は読ませない。
//! ふつうは道具を渡さない（答えるだけ）。深く聞くときは、読むだけの道具（Read、Grep、Glob）を渡し、
//! 図を作った会話があれば、それを写して続ける（`--fork-session`。元の会話には書かない。写しも残さない）。

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

pub enum Piece {
    Text(String),
    /// 道具を使った（深く聞いたとき）。何を読んでいるか
    Reading(String),
    Done,
    Failed(String),
}

pub struct Asking {
    pub rx: Receiver<Piece>,
    child: Option<Arc<Mutex<Child>>>,
}

impl Drop for Asking {
    /// 待っている間に閉じられたら、claude も止める。
    fn drop(&mut self) {
        if let Some(Ok(mut c)) = self.child.as_ref().map(|c| c.lock()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// 1 行の JSON から、答えの続きを取り出す。
fn piece(line: &str) -> Option<Piece> {
    let v: Value = serde_json::from_str(line).ok()?;
    match v["type"].as_str()? {
        "stream_event" if v["event"]["delta"]["type"] == "text_delta" => Some(Piece::Text(v["event"]["delta"]["text"].as_str()?.into())),
        "result" if v["is_error"] == true => Some(Piece::Failed(v["result"].as_str().unwrap_or("claude が失敗しました").into())),
        "result" => Some(Piece::Done),
        "assistant" => v["message"]["content"].as_array()?.iter().find(|c| c["type"] == "tool_use").map(|c| {
            let i = &c["input"];
            let what = [&i["file_path"], &i["pattern"], &i["path"]].into_iter().find_map(|s| s.as_str()).unwrap_or("");
            Piece::Reading(format!("{} {what}", c["name"].as_str().unwrap_or("")))
        }),
        _ => None,
    }
}

/// 答え方。数で縛らず、問いに合わせる（ほかの道具も、Claude Code 2.0 も Codex の新しい版もそうしている）。
/// 最初の文で答えるのは、途中で読むのをやめても要点が伝わるように。60 字は「公用文作成の考え方」の目安。
pub const HOW: &str = "最初の 1 文で、問いに直接答える。そのあとは、問いに合う分だけ足す\
     （「どこ」「はい・いいえ」なら 1〜2 文、「なぜ」「どう動く」なら 3〜5 文が目安。詳しくと頼まれたら長くてよい）。\
     1 文に 1 つのことを、60 字くらいまでで書く。箇条書きにせず、文で書く。";

/// 深く聞くとき：読んでよい場所（なければ、何も読ませない）と、写す会話。
pub struct Deep {
    pub dir: Option<PathBuf>,
    pub session: Option<String>,
}

/// 図を作った会話の記録があるか。なければ、写せない。
pub fn known(session: &str) -> bool {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    std::fs::read_dir(home.join(".claude/projects")).into_iter().flatten().flatten().any(|d| d.path().join(format!("{session}.jsonl")).is_file())
}

pub fn ask(prompt: String, deep: Option<Deep>) -> Asking {
    let (tx, rx) = channel();
    let program = std::env::var("DIAGWALK_CLAUDE").unwrap_or("claude".into());
    let model = std::env::var("DIAGWALK_MODEL").unwrap_or("sonnet".into());
    let mut cmd = Command::new(program);
    cmd.arg("-p");
    if let Some(d) = &deep {
        // 答え方は system prompt にも。質問の中だけだと、読んだコードの後ろで遠くなり、守られなかった
        cmd.args(["--effort", "low", "--append-system-prompt", HOW]);
        if let Some(s) = &d.session {
            cmd.args(["--resume", s, "--fork-session"]);
        }
    }
    match deep.and_then(|d| d.dir) {
        // 作業の場所がなければ、道具は渡さない（一時フォルダーを読ませない）
        None => cmd.args(["--tools", ""]).current_dir(std::env::temp_dir()),
        // 許していない道具は、聞かずに断る（dontAsk）。作業の場所の外も読めない
        Some(dir) => {
            let tools = ["--tools", "Read,Grep,Glob", "--disallowedTools", "mcp__*", "--permission-mode", "dontAsk"];
            cmd.args(tools).args(["--settings", r#"{"disableAllHooks": true}"#]).current_dir(dir)
        }
    };
    let child = cmd
        .args(["--strict-mcp-config", "--setting-sources", "", "--disable-slash-commands", "--no-session-persistence"])
        .args(["--output-format", "stream-json", "--include-partial-messages", "--verbose", "--model", &model])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Piece::Failed(format!("claude を実行できません：{e}")));
            return Asking { rx, child: None };
        }
    };
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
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
            let mut why = String::new();
            let _ = stderr.into_iter().next().expect("piped").take(2000).read_to_string(&mut why);
            let _ = tx.send(Piece::Failed(format!("答えを得られませんでした。{}", why.trim())));
        }
    });
    Asking { rx, child: Some(Arc::new(Mutex::new(child))) }
}

/// 答えの来ない質問。
#[cfg(test)]
pub fn never() -> Asking {
    Asking { rx: channel().1, child: None }
}

/// 決まった答えが届く質問。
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
}
