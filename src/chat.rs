//! `?` then tab for the chat mode: sends the typed question to the conversation open beside (Claude Code or Codex) itself.
//! The conversation's agent answers in the conversation, and also attaches the answer to the diagram with the MCP answer.
//!
//! - Claude Code: `diagwalk mcp` (the conversation's MCP server) opens a relay at run/relay/<pid>.sock.
//!   It puts the text it receives into that conversation's inbox (CLAUDE_CODE_MESSAGING_SOCKET). A child of the conversation sends it, so
//!   it gets through without being stopped, even in allow-everything mode. The relay lives as long as the MCP server (while the conversation is open).
//! - Codex: once `diagwalk mcp` learns the conversation's id from a request's _meta, it opens a relay the same way and puts text in with `codex queue`.
//!   Codex starts an MCP server per conversation and stops it when the conversation closes. So while the relay exists, text put in acts at once
//!   (put into a closed conversation, it would act the next time that is opened). The window offers chat only while the relay exists.
//!
//! The relay always replies before the window takes the request as "busy" (a codex that can't make it is stopped). When stopped, or when no reply comes,
//! it replies that it's unknown whether the text arrived, and the window keeps the waiting mark
//! (removed only when it couldn't be sent; arriving after removal would double up with a retry).

use crate::link::{self, Link, WAIT};
use crate::mcp;
use crate::text::clean;
use crate::tr;
use serde_json::{Value, json};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// The head of text to send. Text that doesn't start with it isn't relayed.
pub const MARK: &str = "[diagwalk]";
/// The length of relayed text (characters).
const MOST: usize = 6000;
/// A request with less time left than this isn't sent (the window would take it as "busy" before sending finished).
const SOON: Duration = Duration::from_millis(300);

/// The result of sending.
#[derive(Debug, PartialEq)]
pub enum Sent {
    Yes,
    /// Couldn't send. Why
    No(String),
    /// Unknown whether it arrived (codex didn't make it in time, no reply came). Why
    Maybe(String),
}

impl Sent {
    fn json(self) -> Value {
        match self {
            Sent::Yes => json!({"ok": true, "text": "sent"}),
            Sent::No(why) => json!({"ok": false, "text": why}),
            Sent::Maybe(why) => json!({"ok": false, "maybe": true, "text": why}),
        }
    }
}

/// That conversation's relay. Relays that don't respond are removed.
pub fn find(relays: &Path, session: &str) -> Option<PathBuf> {
    mcp::windows(relays, Duration::from_millis(500)).into_iter().find(|(_, hello)| hello["session"] == session).map(|(p, _)| p)
}

/// A short id, different on each send (Claude Code silently drops the same text sent twice in a row).
pub fn id() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let micros = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u32);
    format!("{:08x}", (micros ^ std::process::id().rotate_left(16)).wrapping_add(N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9e37_79b9)))
}

/// Sends to the relay of conversation session. On another thread, so the screen doesn't stop. The result is received later.
/// If the relay is gone (the conversation closed), it returns as not sent. If the relay now belongs to another conversation, the relay refuses.
pub fn send(sock: PathBuf, session: String, text: String) -> Receiver<Sent> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let _ = tx.send(post(&sock, &json!({"tool": "tell", "session": session, "text": text, "key": link::key_of(&sock)})));
    });
    rx
}

fn post(sock: &Path, req: &Value) -> Sent {
    let s = match UnixStream::connect(sock) {
        Ok(s) => s,
        Err(e) if matches!(e.kind(), ErrorKind::ConnectionRefused | ErrorKind::NotFound) => return Sent::No(tr!("会話が閉じている", "the conversation is closed").into()),
        Err(e) => return Sent::No(e.to_string()),
    };
    // A failure after connecting may come after the relay received it. The relay replies within WAIT, so wait longer than that
    match mcp::exchange(&s, req, WAIT + Duration::from_secs(2)) {
        Ok(r) if r["ok"] == true => Sent::Yes,
        Ok(r) => {
            let why = r["text"].as_str().unwrap_or_default().to_string();
            if r["maybe"] == true { Sent::Maybe(why) } else { Sent::No(why) }
        }
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => Sent::Maybe(tr!("中継が返事をせずに閉じた", "the relay closed without replying").into()),
        Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Sent::Maybe(tr!("中継から返事が来ない", "no reply from the relay").into()),
        Err(e) => Sent::Maybe(e.to_string()),
    }
}

// --- diagwalk mcp side ---------------------------------------------------------

/// Where relayed text goes. Each belongs to the conversation that started this MCP server (never taken from a request).
pub enum To {
    /// The Claude Code conversation's inbox (CLAUDE_CODE_MESSAGING_SOCKET) and its token
    Inbox(PathBuf, Option<String>),
    /// A Codex conversation. The string is the codex to run
    Codex(String),
}

/// Opens the relay. session is the id of the conversation that started this MCP server.
/// When the returned Link is gone (stdin closed and the MCP server ended), the relay goes too.
/// It is keyed: a request (hello too) must carry the key from relay/<pid>.key (0600), so only who can read that file
/// (the user's windows) can put text into the conversation or learn its id.
pub fn relay(run: &Path, session: String, to: To) -> std::io::Result<Link> {
    let mut link = link::open_keyed(&run.join("relay"), json!({"session": session}))?;
    let asks = std::mem::replace(&mut link.rx, channel().1);
    // One request at a time. Each is fully answered before the window takes it as "busy"
    std::thread::spawn(move || {
        for ask in asks {
            // The window was already told it couldn't be sent: don't send it now
            if ask.late() {
                continue;
            }
            let _ = ask.reply.send(tell(&to, &session, &ask.req, ask.end()).json());
        }
    });
    Ok(link)
}

/// Puts one message into a Codex conversation. If it is open, it answers after the current turn ends.
/// Stdout is the MCP JSON-RPC channel, so nothing is let out there.
pub fn queue(codex: &str, thread: &str, text: &str) -> Command {
    let mut cmd = Command::new(codex);
    cmd.args(["queue", &format!("--thread={thread}"), "--message", text]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    // Its own process group, so what it starts is stopped with it on the deadline
    cmd.process_group(0);
    cmd
}

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

/// The only relay request is tell. Only text starting with [diagwalk] goes into this conversation,
/// with terminal-driving characters dropped and cut to length.
/// end is when it must be done, so the reply reaches the window in time. Not sent when too little is left, checked right
/// before sending (sent after the window gave up, it would double the user's retry).
pub fn tell(to: &To, session: &str, req: &Value, end: Instant) -> Sent {
    let no = |why: &str| Sent::No(why.into());
    let left = || end.saturating_duration_since(Instant::now());
    if req["tool"] != "tell" {
        return no("only hello and tell");
    }
    let Some(text) = req["text"].as_str().map(clean) else { return no("tell needs text") };
    if !text.starts_with(MARK) {
        return no("text must start with [diagwalk]");
    }
    // If the relay name (pid) the window remembered was reused by another conversation's MCP server
    if req["session"] != session {
        return no(tr!("送り先の口は、もう別の会話のもの", "that relay now belongs to another conversation"));
    }
    let late = || no(tr!("間に合わないので、送らなかった", "not sent: too late"));
    if left() < SOON {
        return late();
    }
    let text: String = text.chars().take(MOST).collect();
    match to {
        To::Inbox(inbox, token) => match UnixStream::connect(inbox) {
            Err(e) => Sent::No(format!("{}{e}", tr!("会話の受信箱に入れられない：", "can't reach the conversation's inbox: "))),
            Ok(_) if left() < SOON => late(),
            Ok(mut s) => match s.set_write_timeout(Some(left())).and_then(|()| s.write_all(envelope(session, token.as_deref(), &text).as_bytes())).and_then(|()| s.flush()) {
                Ok(()) => Sent::Yes,
                // Stopped partway through writing. It may have been read
                Err(e) => Sent::Maybe(format!("{}{e}", tr!("会話の受信箱に書き切れない：", "couldn't finish writing to the conversation's inbox: "))),
            },
        },
        To::Codex(codex) => until(queue(codex, session, &text), end),
    }
}

/// Runs it and waits until end. If it doesn't finish, stops it and replies that it's unknown whether it arrived.
/// Stderr is read on another thread (so it doesn't keep waiting if a grandchild holds it).
fn until(mut cmd: Command, end: Instant) -> Sent {
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Sent::No(format!("{}: {e}", cmd.get_program().to_string_lossy())),
    };
    let (tx, err) = channel();
    let mut pipe = child.stderr.take().expect("piped");
    std::thread::spawn(move || {
        let mut b = vec![];
        let _ = pipe.read_to_end(&mut b);
        let _ = tx.send(b);
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Sent::Yes,
            Ok(Some(status)) => {
                // The reason is on the last line (earlier lines are warnings and such)
                let b = err.recv_timeout(Duration::from_millis(200)).unwrap_or_default();
                let last = clean(&String::from_utf8_lossy(&b)).lines().map(str::trim).rfind(|l| !l.is_empty()).map(|l| l.chars().take(300).collect());
                return Sent::No(last.unwrap_or(format!("{} failed ({status})", cmd.get_program().to_string_lossy())));
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                // SAFETY: kill(2) only sends a signal. The child leads its group and isn't reaped yet, so -pid is still ours
                unsafe { kill(-(child.id() as i32), 9) };
                let _ = child.wait();
                return Sent::Maybe(tr!("codex queue が間に合わなかった", "codex queue didn't finish in time").into());
            }
        }
    }
}

/// The lines written to Claude Code's inbox. With a token, an auth line first. Read as a message that came later, after the current turn ends (later).
///
/// session_id is the CLAUDE_CODE_SESSION_ID the MCP server started with. Read from the Claude Code 2.1.335 binary, not
/// tried with a running one: the inbox drops a line whose session_id isn't the current session ("[uds-messaging] Dropping
/// ... session_id mismatch"), and /clear gives the conversation a new session id. So unless /clear restarts the MCP server
/// (unverified), a question relayed after /clear is dropped silently while the window shows it as sent. Leaving
/// session_id out isn't clearly better: in some modes the inbox socket's path is derived from the session too.
pub fn envelope(session: &str, token: Option<&str>, text: &str) -> String {
    let auth = token.map_or(String::new(), |t| format!("{}\n", json!({"type": "auth", "token": t})));
    format!("{auth}{}\n", json!({"type": "user", "priority": "later", "session_id": session, "message": {"role": "user", "content": text}}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use crate::link::tests::{dead, tmp};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    /// An end that leaves plenty of time.
    fn plenty() -> Instant {
        Instant::now() + Duration::from_secs(2)
    }

    /// Stands in for the inbox. Returns the lines received.
    fn inbox(sock: &Path) -> std::thread::JoinHandle<Vec<String>> {
        let l = UnixListener::bind(sock).unwrap();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            BufReader::new(s).lines().map_while(Result::ok).collect()
        })
    }

    /// Stands in for codex.
    fn fake(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    fn sent(rx: Receiver<Sent>) -> Sent {
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn says(s: &Sent, why: &str) -> bool {
        matches!(s, Sent::No(w) if w.contains(why))
    }

    #[test]
    fn the_relay_posts_only_marked_text_to_its_own_session() {
        let dir = tmp("post");
        let sock = dir.join("in.sock");
        let got = inbox(&sock);
        let long = format!("{MARK} ab\u{1b}[31m\u{202e}c\n{}", "あ".repeat(MOST * 2));
        let r = tell(&To::Inbox(sock, Some("tok".into())), "own", &json!({"tool": "tell", "text": long, "session": "own", "inbox": "/elsewhere"}), plenty());
        assert_eq!(r, Sent::Yes);
        let lines = got.join().unwrap();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(serde_json::from_str::<Value>(&lines[0]).unwrap(), json!({"type": "auth", "token": "tok"}));
        let user: Value = serde_json::from_str(&lines[1]).unwrap();
        assert_eq!((&user["type"], &user["priority"], &user["session_id"], &user["message"]["role"]), (&json!("user"), &json!("later"), &json!("own"), &json!("user")), "{user}");
        let content = user["message"]["content"].as_str().unwrap();
        assert!(content.starts_with(&format!("{MARK} ab[31mc\nあ")) && content.chars().count() == MOST, "{}", &content[..40]);
        // No token, no auth line
        assert_eq!(envelope("s", None, "x").lines().count(), 1);
        let nowhere = To::Inbox(dir.join("nowhere.sock"), None);
        for (req, why) in [
            (json!({"tool": "tell", "text": "hello", "session": "own"}), "start with"),
            (json!({"tool": "tell", "text": format!("x{MARK}"), "session": "own"}), "start with"),
            (json!({"tool": "tell", "text": 5}), "needs text"),
            (json!({"tool": "tell"}), "needs text"),
            (json!({"tool": "answer", "text": MARK}), "only"),
            (json!(["tell", MARK]), "only"),
            // The relay the window remembered now belongs to another conversation
            (json!({"tool": "tell", "text": MARK, "session": "someone-else"}), "別の会話"),
            (json!({"tool": "tell", "text": MARK}), "別の会話"),
        ] {
            let r = tell(&nowhere, "own", &req, plenty());
            assert!(says(&r, why), "{req} {r:?}");
        }
        let ok = json!({"tool": "tell", "text": MARK, "session": "own"});
        assert!(says(&tell(&nowhere, "own", &ok, plenty()), "受信箱"));
        // A request after the window took it as "busy" isn't sent
        assert!(says(&tell(&nowhere, "own", &ok, Instant::now()), "間に合わない"));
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
        assert_eq!(std::fs::metadata(run.join("relay")).unwrap().permissions().mode() & 0o777, 0o700);
        // only who can read the key (0600, beside the socket) gets an answer; hello then says only the conversation's id
        let key = mine.with_extension("key");
        assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
        let k = link::key_of(&mine).unwrap();
        assert!(k.len() == 32 && k.chars().all(|c| c.is_ascii_hexdigit()), "{k}");
        let ask = |req: Value| mcp::send(&mine, &req, Duration::from_secs(5)).unwrap();
        assert_eq!(ask(json!({"tool": "hello", "key": k})), json!({"session": "s1"}));
        for req in [json!({"tool": "hello"}), json!({"tool": "hello", "key": "0".repeat(32)}), json!({"tool": "tell", "session": "s1", "text": format!("{MARK} 0")})] {
            let r = ask(req.clone());
            assert!(r["ok"] == false && r["text"].as_str().unwrap().contains("鍵") && r.get("session").is_none(), "{req} {r}");
        }
        assert_eq!(find(&run.join("relay"), "s2"), None);
        assert_eq!(find(&run.join("relay"), "s1"), Some(mine.clone()));
        assert_eq!(find(&dir.join("nowhere"), "s1"), None);
        // The relay isn't counted as a window
        assert!(mcp::windows(&run, Duration::from_secs(1)).is_empty());
        assert_eq!(sent(send(mine.clone(), "s1".into(), format!("{MARK} 1"))), Sent::Yes);
        let lines = got.join().unwrap();
        assert!(lines.len() == 1 && lines[0].contains("\"session_id\":\"s1\"") && lines[0].contains(&format!("{MARK} 1")), "{lines:?}");
        drop(link);
        assert!(!mine.exists() && !key.exists(), "no relay left once the MCP server ends");
        assert!(says(&sent(send(mine, "s1".into(), format!("{MARK} 2"))), "会話が閉じている"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_relay_that_cant_listen_leaves_no_key() {
        let dir = tmp("nokey");
        // too long a path for a socket (104 bytes on macOS, 108 on Linux)
        let run = dir.join("x".repeat(110));
        assert!(relay(&run, "s1".into(), To::Codex("codex".into())).is_err());
        assert_eq!(std::fs::read_dir(run.join("relay")).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_relay_left_behind_by_a_killed_mcp_server_is_a_closed_conversation_and_is_cleared() {
        let dir = tmp("left");
        // A killed MCP server (when Codex closes the conversation): only the relay's file is left
        let sock = dir.join("9.sock");
        drop(UnixListener::bind(&sock).unwrap());
        dead(&sock);
        assert_eq!(sent(send(sock.clone(), "t1".into(), format!("{MARK} 1"))), Sent::No("会話が閉じている".into()));
        assert_eq!(find(&dir, "t1"), None);
        assert!(!sock.exists(), "a relay that doesn't respond is removed");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_relay_that_closes_without_replying_may_have_sent_it() {
        let dir = tmp("noreply");
        let l = UnixListener::bind(dir.join("r.sock")).unwrap();
        let rx = send(dir.join("r.sock"), "t1".into(), format!("{MARK} 1"));
        // Fell over after receiving, before replying (the conversation closed and the MCP server stopped)
        let (s, _) = l.accept().unwrap();
        BufReader::new(&s).read_line(&mut String::new()).unwrap();
        drop(s);
        assert_eq!(sent(rx), Sent::Maybe("中継が返事をせずに閉じた".into()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_codex_relay_queues_only_marked_text_to_its_own_thread() {
        let dir = tmp("queue");
        // Stands in for codex: writes down the arguments it got
        let codex = fake(&dir, "codex", r#"printf '%s\n' "$@" > "$0.args""#);
        let args = format!("{codex}.args");
        let link = relay(&dir.join("run"), "t1".into(), To::Codex(codex.clone())).unwrap();
        let mine = dir.join(format!("run/relay/{}.sock", std::process::id()));
        assert_eq!(find(&dir.join("run/relay"), "t1"), Some(mine.clone()));
        // Even if a request names another thread, text goes into this MCP server's conversation
        let r = mcp::send(&mine, &json!({"tool": "tell", "text": format!("{MARK} q\u{1b}[2J"), "thread": "t9", "session": "t1", "key": link::key_of(&mine)}), Duration::from_secs(10)).unwrap();
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(std::fs::read_to_string(&args).unwrap(), format!("queue\n--thread=t1\n--message\n{MARK} q[2J\n"));
        // For another conversation (the relay the window remembered was reused) or text without the mark, codex isn't run
        std::fs::remove_file(&args).unwrap();
        assert!(says(&sent(send(mine.clone(), "t9".into(), format!("{MARK} q"))), "別の会話"));
        assert!(says(&sent(send(mine.clone(), "t1".into(), "q".into())), "start with"));
        assert!(!Path::new(&args).exists());
        // If codex fails, the reason (last line; earlier ones are warnings and such) is returned. Without a reason, how it ended
        let ask = json!({"tool": "tell", "text": MARK, "session": "t1"});
        let broken = fake(&dir, "broken", "echo 'warning: x' >&2; echo 'no thread' >&2; echo >&2; exit 1");
        assert_eq!(tell(&To::Codex(broken), "t1", &ask, plenty()), Sent::No("no thread".into()));
        let silent = fake(&dir, "silent", "exit 3");
        assert!(says(&tell(&To::Codex(silent), "t1", &ask, plenty()), "exit status: 3"));
        // Doesn't keep waiting when a grandchild holds stderr
        let holder = fake(&dir, "holder", "sleep 3 & exit 4");
        let start = Instant::now();
        assert!(says(&tell(&To::Codex(holder), "t1", &ask, plenty()), "exit status: 4"));
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        assert!(says(&tell(&To::Codex(dir.join("none").display().to_string()), "t1", &ask, plenty()), "none"));
        drop(link);
        assert!(!mine.exists(), "no relay left once the MCP server ends (the Codex conversation closed)");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_slow_codex_is_stopped_before_the_window_gives_up_and_hello_is_answered_meanwhile() {
        let dir = tmp("slow");
        let codex = fake(&dir, "codex", r#"printf '%s\n' "$@" > "$0.args"; exec sleep 5"#);
        let args = format!("{codex}.args");
        let link = relay(&dir.join("run"), "t1".into(), To::Codex(codex)).unwrap();
        let relays = dir.join("run/relay");
        let mine = relays.join(format!("{}.sock", std::process::id()));
        let start = Instant::now();
        let rx = send(mine.clone(), "t1".into(), format!("{MARK} 1"));
        while !Path::new(&args).exists() {
            assert!(start.elapsed() < Duration::from_secs(2), "codex didn't start");
            std::thread::sleep(Duration::from_millis(10));
        }
        // hello is still answered while waiting for codex (the window keeps offering chat)
        assert_eq!(find(&relays, "t1"), Some(mine.clone()));
        // Stopped before the window takes it as "busy", replying that it's unknown whether it arrived (not that it couldn't be sent)
        let got = sent(rx);
        assert!(matches!(&got, Sent::Maybe(w) if w.contains("間に合わなかった")), "{got:?}");
        assert!(start.elapsed() < WAIT, "{:?}", start.elapsed());
        drop(link);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_codex_stopped_on_the_deadline_takes_what_it_started_with_it() {
        let dir = tmp("group");
        let codex = fake(&dir, "codex", r#"sleep 30 & echo $! > "$0.kid"; wait"#);
        let ask = json!({"tool": "tell", "text": MARK, "session": "t1"});
        let got = tell(&To::Codex(codex.clone()), "t1", &ask, Instant::now() + Duration::from_millis(800));
        assert!(matches!(&got, Sent::Maybe(_)), "{got:?}");
        let kid = std::fs::read_to_string(format!("{codex}.kid")).unwrap();
        let alive = || Command::new("kill").args(["-0", kid.trim()]).stderr(Stdio::null()).status().unwrap().success();
        let start = Instant::now();
        while alive() {
            assert!(start.elapsed() < Duration::from_secs(2), "codex's child {} survived", kid.trim());
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tell_the_window_gave_up_on_is_not_sent_later() {
        let dir = tmp("gaveup");
        let codex = fake(&dir, "codex", r#"printf '%s\n' "$@" > "$0.args""#);
        // The relay was busy with an earlier request
        let link = link::listen(dir.join("r.sock"), json!({"session": "t1"}), None).unwrap();
        let got = sent(send(dir.join("r.sock"), "t1".into(), format!("{MARK} 1")));
        assert!(matches!(got, Sent::No(_)), "{got:?}");
        // Not sent even once free (the window said it couldn't be sent; arriving later would double up with a retry)
        let ask = link.rx.try_recv().unwrap();
        assert!(ask.late());
        assert!(says(&tell(&To::Codex(codex.clone()), "t1", &ask.req, ask.end()), "間に合わない"));
        assert!(!Path::new(&format!("{codex}.args")).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_message_has_its_own_id_and_codex_gets_it_as_a_queued_message() {
        let ids: std::collections::BTreeSet<String> = (0..1000).map(|_| id()).collect();
        assert_eq!(ids.len(), 1000);
        assert!(ids.iter().all(|i| i.len() == 8 && i.chars().all(|c| c.is_ascii_hexdigit())));
        let cmd = queue("codex", "t1", "[diagwalk] x\ny");
        let args: Vec<&std::ffi::OsStr> = cmd.get_args().collect();
        assert_eq!(args, ["queue", "--thread=t1", "--message", "[diagwalk] x\ny"]);
    }
}
