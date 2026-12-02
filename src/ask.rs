//! 質問を `claude -p` に渡し、答えを届いた順に受け取る。道具も設定も渡さない：答えるだけで、何も実行できない。

use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

pub enum Piece {
    Text(String),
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
        _ => None,
    }
}

pub fn ask(prompt: String) -> Asking {
    let (tx, rx) = channel();
    let program = std::env::var("DIAGWALK_CLAUDE").unwrap_or("claude".into());
    let model = std::env::var("DIAGWALK_MODEL").unwrap_or("sonnet".into());
    let child = Command::new(program)
        .args(["-p", "--tools", "", "--strict-mcp-config", "--setting-sources", "", "--disable-slash-commands", "--no-session-persistence"])
        .args(["--output-format", "stream-json", "--include-partial-messages", "--verbose", "--model", &model])
        .current_dir(std::env::temp_dir())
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
                over |= !matches!(p, Piece::Text(_));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_taken_piece_by_piece() {
        let text = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"こ"}}}"#;
        assert!(matches!(piece(text), Some(Piece::Text(t)) if t == "こ"));
        assert!(matches!(piece(r#"{"type":"result","is_error":false,"result":"x"}"#), Some(Piece::Done)));
        assert!(matches!(piece(r#"{"type":"result","is_error":true,"result":"だめ"}"#), Some(Piece::Failed(t)) if t == "だめ"));
        for other in ["", "not json", r#"{"type":"system"}"#, r#"{"type":"assistant","message":{}}"#, r#"{"type":"stream_event","event":{"type":"message_stop"}}"#] {
            assert!(piece(other).is_none(), "{other}");
        }
    }
}
