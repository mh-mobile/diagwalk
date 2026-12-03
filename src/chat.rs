//! `?` のあと tab で「会」：打った質問を、隣で開いている会話（Claude Code か Codex）そのものに送る。
//! 会話のエージェントは、会話の中で答え、MCP の answer で図にも付ける。
//!
//! - Claude Code：`diagwalk mcp`（会話の MCP サーバー）が、run/relay/<pid>.sock で中継の口を開く。
//!   受け取った文を、その会話の受信箱（CLAUDE_CODE_MESSAGING_SOCKET）へ入れる。会話の子が送るので、
//!   すべて許すモードでも止められずに届く。口は MCP サーバーと同じだけ生きる（会話が開いている間）。
//! - Codex：窓が、その会話の id を添えた MCP の頼みを受けたら、`codex queue` で送る。

use crate::link::{self, Link};
use crate::mcp;
use crate::text::clean;
use crate::tr;
use serde_json::{Value, json};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// 送る文の頭。これで始まらない文は、中継しない。
pub const MARK: &str = "[diagwalk]";
/// 中継する文の長さ（字）。
const MOST: usize = 6000;

/// 送り先。
#[derive(Clone, PartialEq, Debug)]
pub enum Route {
    /// Claude Code の会話の MCP サーバーが開いた中継の口
    Relay(PathBuf),
    /// Codex の会話（スレッドの id）
    Codex(String),
}

/// その会話の中継の口。応えない口は消す。
pub fn find(relays: &Path, session: &str) -> Option<PathBuf> {
    mcp::windows(relays, Duration::from_millis(500)).into_iter().find(|(_, hello)| hello["session"] == session).map(|(p, _)| p)
}

/// 送るたびに違う、短い id（Claude Code は、同じ文を続けて送ると黙って捨てる）。
pub fn id() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let micros = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u32);
    format!("{:08x}", (micros ^ std::process::id().rotate_left(16)).wrapping_add(N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9)))
}

/// 送る。画面を止めないよう、別の糸で。結果は、あとで受け取る。
pub fn send(route: Route, text: String) -> Receiver<Result<(), String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let done = match route {
            Route::Relay(sock) => match mcp::send(&sock, &json!({"tool": "tell", "text": text}), Duration::from_secs(5)) {
                Ok(r) if r["ok"] == true => Ok(()),
                Ok(r) => Err(r["text"].as_str().unwrap_or_default().to_string()),
                Err(e) => Err(e.to_string()),
            },
            Route::Codex(thread) => match queue(&thread, &text).output() {
                Ok(o) if o.status.success() => Ok(()),
                Ok(o) => Err(clean(String::from_utf8_lossy(&o.stderr).trim()).chars().take(300).collect()),
                Err(e) => Err(e.to_string()),
            },
        };
        let _ = tx.send(done);
    });
    rx
}

/// Codex の会話に 1 通入れる。開いていれば、いまの番が終わったあとに答える。
/// 画面は生の入力のモードなので、端末には何も出させない。
pub fn queue(thread: &str, text: &str) -> Command {
    let mut cmd = Command::new(std::env::var("DIAGWALK_CODEX").unwrap_or("codex".into()));
    cmd.args(["queue", "--thread", thread, "--message", text]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

// --- diagwalk mcp の側 ---------------------------------------------------------

/// 中継の口を開く。inbox と session と token は、この MCP サーバーを起こした会話のもの（頼みからは受け取らない）。
/// 返した Link がなくなると（標準入力が閉じて MCP サーバーが終わると）、口も消える。
pub fn relay(run: &Path, session: String, inbox: PathBuf, token: Option<String>) -> std::io::Result<Link> {
    let mut link = link::open(&run.join("relay"), json!({"session": session}))?;
    let asks = std::mem::replace(&mut link.rx, channel().1);
    std::thread::spawn(move || {
        for ask in asks {
            let _ = ask.reply.send(tell(&inbox, &session, token.as_deref(), &ask.req));
        }
    });
    Ok(link)
}

/// 中継の頼みは tell だけ。文は [diagwalk] で始まるものだけ、端末を動かす字を落とし、長さを切って、この会話の受信箱へ。
pub fn tell(inbox: &Path, session: &str, token: Option<&str>, req: &Value) -> Value {
    let no = |why: &str| json!({"ok": false, "text": why});
    if req["tool"] != "tell" {
        return no("only hello and tell");
    }
    let Some(text) = req["text"].as_str().map(clean) else { return no("tell needs text") };
    if !text.starts_with(MARK) {
        return no("text must start with [diagwalk]");
    }
    let text: String = text.chars().take(MOST).collect();
    let posted = UnixStream::connect(inbox).and_then(|mut s| {
        s.set_write_timeout(Some(Duration::from_secs(2)))?;
        s.write_all(envelope(session, token, &text).as_bytes())?;
        s.flush()
    });
    match posted {
        Ok(()) => json!({"ok": true, "text": "sent"}),
        Err(e) => no(&format!("{}{e}", tr!("会話の受信箱に入れられない：", "can't reach the conversation's inbox: "))),
    }
}

/// Claude Code の受信箱へ書く行。token があれば先に auth の行。あとから来た文として、いまの番が終わってから読ませる（later）。
pub fn envelope(session: &str, token: Option<&str>, text: &str) -> String {
    let auth = token.map_or(String::new(), |t| format!("{}\n", json!({"type": "auth", "token": t})));
    format!("{auth}{}\n", json!({"type": "user", "priority": "later", "session_id": session, "message": {"role": "user", "content": text}}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::tests::tmp;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    /// 受信箱の代わり。届いた行を返す。
    fn inbox(sock: &Path) -> std::thread::JoinHandle<Vec<String>> {
        let l = UnixListener::bind(sock).unwrap();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            BufReader::new(s).lines().map_while(Result::ok).collect()
        })
    }

    #[test]
    fn the_relay_posts_only_marked_text_to_its_own_session() {
        let dir = tmp("post");
        let sock = dir.join("in.sock");
        let got = inbox(&sock);
        let long = format!("{MARK} ab\u{1b}[31m\u{202e}c\n{}", "あ".repeat(MOST * 2));
        let r = tell(&sock, "own", Some("tok"), &json!({"tool": "tell", "text": long, "session": "someone-else", "inbox": "/elsewhere"}));
        assert_eq!(r["ok"], true, "{r}");
        let lines = got.join().unwrap();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(serde_json::from_str::<Value>(&lines[0]).unwrap(), json!({"type": "auth", "token": "tok"}));
        let user: Value = serde_json::from_str(&lines[1]).unwrap();
        assert_eq!((&user["type"], &user["priority"], &user["session_id"], &user["message"]["role"]), (&json!("user"), &json!("later"), &json!("own"), &json!("user")), "{user}");
        let content = user["message"]["content"].as_str().unwrap();
        assert!(content.starts_with(&format!("{MARK} ab[31mc\nあ")) && content.chars().count() == MOST, "{}", &content[..40]);
        // token がなければ auth の行はない
        assert_eq!(envelope("s", None, "x").lines().count(), 1);
        for (req, why) in [
            (json!({"tool": "tell", "text": "hello"}), "start with"),
            (json!({"tool": "tell", "text": format!("x{MARK}")}), "start with"),
            (json!({"tool": "tell", "text": 5}), "needs text"),
            (json!({"tool": "tell"}), "needs text"),
            (json!({"tool": "answer", "text": MARK}), "only"),
            (json!(["tell", MARK]), "only"),
        ] {
            let r = tell(&dir.join("nowhere.sock"), "own", None, &req);
            assert!(r["ok"] == false && r["text"].as_str().unwrap().contains(why), "{req} {r}");
        }
        assert!(tell(&dir.join("nowhere.sock"), "own", None, &json!({"tool": "tell", "text": MARK}))["text"].as_str().unwrap().contains("受信箱"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_relay_is_found_by_its_session_and_goes_away_with_the_mcp_server() {
        let dir = tmp("relay");
        let run = dir.join("run");
        let sock = dir.join("in.sock");
        let got = inbox(&sock);
        let link = relay(&run, "s1".into(), sock, None).unwrap();
        let mine = run.join(format!("relay/{}.sock", std::process::id()));
        assert!(mine.exists());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(run.join("relay")).unwrap().permissions().mode() & 0o777, 0o700);
        // hello は会話の id だけ
        assert_eq!(mcp::send(&mine, &json!({"tool": "hello"}), Duration::from_secs(5)).unwrap(), json!({"session": "s1"}));
        assert_eq!(find(&run.join("relay"), "s2"), None);
        assert_eq!(find(&run.join("relay"), "s1"), Some(mine.clone()));
        assert_eq!(find(&dir.join("nowhere"), "s1"), None);
        // 中継の口は、窓とは数えない
        assert!(mcp::windows(&run, Duration::from_secs(1)).is_empty());
        let rx = send(Route::Relay(mine.clone()), format!("{MARK} 1"));
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Ok(()));
        assert!(got.join().unwrap()[0].contains("\"session_id\":\"s1\""));
        drop(link);
        assert!(!mine.exists(), "MCP サーバーが終わったら、口は残さない");
        let rx = send(Route::Relay(mine), format!("{MARK} 2"));
        assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_message_has_its_own_id_and_codex_gets_it_as_a_queued_message() {
        let ids: std::collections::BTreeSet<String> = (0..1000).map(|_| id()).collect();
        assert_eq!(ids.len(), 1000);
        assert!(ids.iter().all(|i| i.len() == 8 && i.chars().all(|c| c.is_ascii_hexdigit())));
        let cmd = queue("t1", "[diagwalk] x\ny");
        let args: Vec<&std::ffi::OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["queue", "--thread", "t1", "--message", "[diagwalk] x\ny"]);
    }
}
