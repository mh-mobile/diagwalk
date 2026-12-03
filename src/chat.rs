//! `?` のあと tab で「会」：打った質問を、隣で開いている会話（Claude Code か Codex）そのものに送る。
//! 会話のエージェントは、会話の中で答え、MCP の answer で図にも付ける。
//!
//! - Claude Code：`diagwalk mcp`（会話の MCP サーバー）が、run/relay/<pid>.sock で中継の口を開く。
//!   受け取った文を、その会話の受信箱（CLAUDE_CODE_MESSAGING_SOCKET）へ入れる。会話の子が送るので、
//!   すべて許すモードでも止められずに届く。口は MCP サーバーと同じだけ生きる（会話が開いている間）。
//! - Codex：`diagwalk mcp` が、頼みの _meta でその会話の id を知ったら、同じく中継の口を開き、`codex queue` で入れる。
//!   Codex は会話ごとに MCP サーバーを起こし、会話を閉じると止める。だから口がある間は、入れた文がすぐ動く
//!   （閉じた会話に入れると、次に開いたときに動いてしまう）。窓は、口がある間だけ会を出す。

use crate::link::{self, Link};
use crate::mcp;
use crate::text::clean;
use crate::tr;
use serde_json::{Value, json};
use std::io::{ErrorKind, Write};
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

/// 中継の口へ送る。画面を止めないよう、別の糸で。結果は、あとで受け取る。
/// 口がもうなければ（会話が閉じた）、送れなかったと返る。どこにも残らない。
pub fn send(sock: PathBuf, text: String) -> Receiver<Result<(), String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let done = match mcp::send(&sock, &json!({"tool": "tell", "text": text}), Duration::from_secs(5)) {
            Ok(r) if r["ok"] == true => Ok(()),
            Ok(r) => Err(r["text"].as_str().unwrap_or_default().to_string()),
            Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => Err(tr!("会話が閉じている", "the conversation is closed").into()),
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(done);
    });
    rx
}

// --- diagwalk mcp の側 ---------------------------------------------------------

/// 中継した文を入れる先。どれも、この MCP サーバーを起こした会話のもの（頼みからは受け取らない）。
pub enum To {
    /// Claude Code の会話の受信箱（CLAUDE_CODE_MESSAGING_SOCKET）と、その token
    Inbox(PathBuf, Option<String>),
    /// Codex の会話。中の文字列は、走らせる codex
    Codex(String),
}

/// 中継の口を開く。session は、この MCP サーバーを起こした会話の id。
/// 返した Link がなくなると（標準入力が閉じて MCP サーバーが終わると）、口も消える。
pub fn relay(run: &Path, session: String, to: To) -> std::io::Result<Link> {
    let mut link = link::open(&run.join("relay"), json!({"session": session}))?;
    let asks = std::mem::replace(&mut link.rx, channel().1);
    std::thread::spawn(move || {
        for ask in asks {
            let _ = ask.reply.send(tell(&to, &session, &ask.req));
        }
    });
    Ok(link)
}

/// Codex の会話に 1 通入れる。開いていれば、いまの番が終わったあとに答える。
/// 標準出力は MCP の JSON-RPC の道なので、何も出させない。
pub fn queue(codex: &str, thread: &str, text: &str) -> Command {
    let mut cmd = Command::new(codex);
    cmd.args(["queue", "--thread", thread, "--message", text]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd
}

/// 中継の頼みは tell だけ。文は [diagwalk] で始まるものだけ、端末を動かす字を落とし、長さを切って、この会話へ。
pub fn tell(to: &To, session: &str, req: &Value) -> Value {
    let no = |why: &str| json!({"ok": false, "text": why});
    if req["tool"] != "tell" {
        return no("only hello and tell");
    }
    let Some(text) = req["text"].as_str().map(clean) else { return no("tell needs text") };
    if !text.starts_with(MARK) {
        return no("text must start with [diagwalk]");
    }
    let text: String = text.chars().take(MOST).collect();
    let posted = match to {
        To::Inbox(inbox, token) => UnixStream::connect(inbox)
            .and_then(|mut s| {
                s.set_write_timeout(Some(Duration::from_secs(2)))?;
                s.write_all(envelope(session, token.as_deref(), &text).as_bytes())?;
                s.flush()
            })
            .map_err(|e| format!("{}{e}", tr!("会話の受信箱に入れられない：", "can't reach the conversation's inbox: "))),
        To::Codex(codex) => match queue(codex, session, &text).output() {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => Err(clean(String::from_utf8_lossy(&o.stderr).trim()).chars().take(300).collect()),
            Err(e) => Err(format!("{codex}: {e}")),
        },
    };
    match posted {
        Ok(()) => json!({"ok": true, "text": "sent"}),
        Err(why) => no(&why),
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
        let r = tell(&To::Inbox(sock, Some("tok".into())), "own", &json!({"tool": "tell", "text": long, "session": "someone-else", "inbox": "/elsewhere"}));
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
            let r = tell(&To::Inbox(dir.join("nowhere.sock"), None), "own", &req);
            assert!(r["ok"] == false && r["text"].as_str().unwrap().contains(why), "{req} {r}");
        }
        assert!(tell(&To::Inbox(dir.join("nowhere.sock"), None), "own", &json!({"tool": "tell", "text": MARK}))["text"].as_str().unwrap().contains("受信箱"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_relay_is_found_by_its_session_and_goes_away_with_the_mcp_server() {
        let dir = tmp("relay");
        let run = dir.join("run");
        let sock = dir.join("in.sock");
        let got = inbox(&sock);
        let link = relay(&run, "s1".into(), To::Inbox(sock, None)).unwrap();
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
        let rx = send(mine.clone(), format!("{MARK} 1"));
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), Ok(()));
        assert!(got.join().unwrap()[0].contains("\"session_id\":\"s1\""));
        drop(link);
        assert!(!mine.exists(), "MCP サーバーが終わったら、口は残さない");
        let rx = send(mine, format!("{MARK} 2"));
        assert!(rx.recv_timeout(Duration::from_secs(10)).unwrap().is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_codex_relay_queues_only_marked_text_to_its_own_thread() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("queue");
        // codex の代わり：渡された引数を書き残す。失敗する版は、わけを出して止まる
        let fake = |name: &str, body: &str| {
            let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p.display().to_string()
        };
        let codex = fake("codex", r#"printf '%s\n' "$@" > "$0.args""#);
        let link = relay(&dir.join("run"), "t1".into(), To::Codex(codex.clone())).unwrap();
        let mine = dir.join(format!("run/relay/{}.sock", std::process::id()));
        assert_eq!(find(&dir.join("run/relay"), "t1"), Some(mine.clone()));
        // 頼みに別の会話が書いてあっても、入れるのは、この MCP サーバーの会話
        let r = mcp::send(&mine, &json!({"tool": "tell", "text": format!("{MARK} q\u{1b}[2J"), "thread": "t9", "session": "t9"}), Duration::from_secs(10)).unwrap();
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(std::fs::read_to_string(format!("{codex}.args")).unwrap(), format!("queue\n--thread\nt1\n--message\n{MARK} q[2J\n"));
        // 印のない文では、codex を走らせない
        std::fs::remove_file(format!("{codex}.args")).unwrap();
        let r = mcp::send(&mine, &json!({"tool": "tell", "text": "q"}), Duration::from_secs(10)).unwrap();
        assert!(r["ok"] == false && !std::path::Path::new(&format!("{codex}.args")).exists(), "{r}");
        // codex が失敗したら、そのわけを返す
        let broken = fake("broken", "echo 'no thread' >&2; exit 1");
        assert_eq!(tell(&To::Codex(broken), "t1", &json!({"tool": "tell", "text": MARK})), json!({"ok": false, "text": "no thread"}));
        drop(link);
        assert!(!mine.exists(), "MCP サーバーが終わったら（Codex の会話が閉じたら）、口は残さない");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_message_has_its_own_id_and_codex_gets_it_as_a_queued_message() {
        let ids: std::collections::BTreeSet<String> = (0..1000).map(|_| id()).collect();
        assert_eq!(ids.len(), 1000);
        assert!(ids.iter().all(|i| i.len() == 8 && i.chars().all(|c| c.is_ascii_hexdigit())));
        let cmd = queue("codex", "t1", "[diagwalk] x\ny");
        let args: Vec<&std::ffi::OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["queue", "--thread", "t1", "--message", "[diagwalk] x\ny"]);
    }
}
