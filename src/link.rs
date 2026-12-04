//! The link to agents. `diagwalk mcp` (the agent's MCP server) makes requests to open windows.
//! A window waits at ~/.diagwalk/run/<pid>.sock and answers one line of JSON with one line.
//! Only the main loop, which runs the screen, reads and writes the diagram's state. The threads here take requests, pass them on and wait for the reply.
//! Only hello (the open diagrams and conversation ids, for choosing a window) is answered by the thread even when the main loop is busy.

use crate::finish;
use crate::graph::Way;
use crate::talk::{self, Place, Talk};
use crate::text::{clean, flat, ja};
use crate::tr;
use crate::chat::MARK;
use crate::view::{Mode, Target, View, chat, deep};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// A request passed to the main loop, and where the reply goes.
pub struct Ask {
    pub req: Value,
    pub reply: Sender<Value>,
    at: Instant,
    /// QUEUED, then TAKEN by the one doing it or GIVEN_UP by the thread, whichever comes first
    state: Arc<AtomicU8>,
}

const QUEUED: u8 = 0;
const TAKEN: u8 = 1;
const GIVEN_UP: u8 = 2;

/// How long to wait for the main loop's reply.
pub const WAIT: Duration = Duration::from_secs(3);

impl Ask {
    /// When whoever does the ask must be done with it, so the reply still arrives before the window sending it gives up.
    pub fn end(&self) -> Instant {
        self.at + WAIT - Duration::from_millis(500)
    }

    /// Call once, right before doing the ask: it claims it. True when the thread already told the agent diagwalk was busy;
    /// then it must not be done (done late, it would double the agent's retry). Once claimed, the thread waits for the reply
    /// instead of saying busy.
    pub fn late(&self) -> bool {
        self.state.compare_exchange(QUEUED, TAKEN, Ordering::SeqCst, Ordering::SeqCst) == Err(GIVEN_UP)
    }
}

/// A listening socket. Removes the socket file when dropped (on exit, or when unwinding after a crash).
pub struct Link {
    sock: PathBuf,
    stop: Arc<AtomicBool>,
    pub rx: Receiver<Ask>,
}

impl Drop for Link {
    fn drop(&mut self) {
        // Wake the accept loop so it ends: the listener closes and the threads serving it let go
        // (a relay closed while its MCP server goes on, e.g. for a second Codex thread, held them until exit)
        self.stop.store(true, Ordering::Relaxed);
        let _ = UnixStream::connect(&self.sock);
        let _ = std::fs::remove_file(&self.sock);
        let _ = std::fs::remove_file(self.sock.with_extension("key")); // a keyed link's key (none for a window)
    }
}

/// Where windows wait.
pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".diagwalk/run")
}

/// Makes <pid>.sock in run and waits there. Only the user can enter run (0700).
pub fn open(run: &Path, hello: Value) -> std::io::Result<Link> {
    listen(sock_in(run)?, hello, None)
}

/// Like open, and every request (hello too) must carry the key ("key"). The key is written to <pid>.key (0600)
/// beside the socket, where only the owner (the window) can read it.
pub fn open_keyed(run: &Path, hello: Value) -> std::io::Result<Link> {
    let sock = sock_in(run)?;
    let path = sock.with_extension("key");
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    let key: String = b.iter().map(|x| format!("{x:02x}")).collect();
    // The key goes after the socket is bound: a window clearing away the dead socket of an earlier process with
    // the same pid removes its key too, which would be this one's if written before (mcp::windows checks only the socket)
    let link = listen(sock, hello, Some(key.clone()))?;
    let _ = std::fs::remove_file(&path); // left by that earlier process
    // On failure the link is dropped, which removes the socket and the key
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?.write_all(key.as_bytes())?;
    Ok(link)
}

/// The key a keyed socket wants (from its .key file), if it has one.
pub fn key_of(sock: &Path) -> Option<String> {
    std::fs::read_to_string(sock.with_extension("key")).ok()
}

fn sock_in(run: &Path) -> std::io::Result<PathBuf> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(run)?;
    std::fs::set_permissions(run, std::fs::Permissions::from_mode(0o700))?;
    Ok(run.join(format!("{}.sock", std::process::id())))
}

pub fn listen(sock: PathBuf, hello: Value, key: Option<String>) -> std::io::Result<Link> {
    let _ = std::fs::remove_file(&sock); // left by a window with the same pid that died before
    let listener = UnixListener::bind(&sock)?;
    let (tx, rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    // A thread per connection. hello is answered at once even while a request awaits its reply
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            if stopped.load(Ordering::Relaxed) {
                break;
            }
            let (hello, key, tx) = (hello.clone(), key.clone(), tx.clone());
            std::thread::spawn(move || serve(s, &hello, key.as_deref(), &tx));
        }
    });
    Ok(Link { sock, stop, rx })
}

fn serve(s: UnixStream, hello: &Value, key: Option<&str>, tx: &Sender<Ask>) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut out = s.try_clone()?;
    for line in BufReader::new(s.take(1 << 20)).lines() {
        let req: Value = serde_json::from_str(&line?).unwrap_or_default();
        let reply = if key.is_some_and(|k| req["key"] != k) {
            no(tr!("中継の鍵が合わない", "the relay's key doesn't match"))
        } else if req["tool"] == "hello" {
            hello.clone()
        } else {
            let (back, answer) = channel();
            let state = Arc::new(AtomicU8::new(QUEUED));
            match tx.send(Ask { req, reply: back, at: Instant::now(), state: state.clone() }) {
                Ok(()) => match answer.recv_timeout(WAIT) {
                    Ok(r) => r,
                    // While the main loop has an editor open (e after Q), it can't reply. Given up for good: it won't be done later
                    Err(_) if state.compare_exchange(QUEUED, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst).is_ok() => {
                        no(tr!("diagwalk が手を離せない（エディタを開いているなど）。少しして、もう一度", "diagwalk is busy (an editor may be open). Try again shortly"))
                    }
                    // Taken in time and being done: wait for what came of it (a window sending to a relay waits WAIT + 2 s)
                    Err(_) => answer.recv_timeout(Duration::from_secs(1)).unwrap_or_else(|_| {
                        json!({"ok": false, "maybe": true, "text": tr!("diagwalk が時間内に答えなかった。行われたかもしれない", "diagwalk didn't answer in time; it may have been done")})
                    }),
                },
                Err(_) => no(tr!("diagwalk は終わるところ", "diagwalk is closing")),
            }
        };
        writeln!(out, "{reply}")?;
    }
    Ok(())
}

fn ok(text: String) -> Value {
    json!({"ok": true, "text": text})
}

fn no(text: impl Into<String>) -> Value {
    json!({"ok": false, "text": text.into()})
}

/// The open diagrams, and the conversations that opened them, for choosing a window.
pub fn hello(views: &[View]) -> Value {
    let list: Vec<Value> = views.iter().map(|v| json!({"title": v.d.title, "file": v.page.display().to_string(), "session": v.conversation, "repo": v.repo.as_ref().map(|r| r.display().to_string())})).collect();
    json!({"pid": std::process::id(), "diagrams": list})
}

/// Answers on the main loop. at is the diagram being viewed; summing is whether Q's summary is open.
pub fn answer(views: &mut [View], at: usize, summing: bool, req: &Value) -> Value {
    let args = &req["args"];
    match req["tool"].as_str().unwrap_or("") {
        "look" => ok(look(views, at, summing)),
        "diagram" => ok(diagram(&views[at])),
        "show" if summing => no(tr!("いま Q のまとめを開いているので、画面を動かさなかった。少しして、もう一度", "The user is in the Q summary, so the screen wasn't moved. Try again shortly")),
        "show" => {
            let v = &mut views[at];
            match target(v, args).and_then(|t| v.point(t, args["note"].as_str().unwrap_or("")).map_err(String::from)) {
                Ok(()) => ok(format!("The screen now shows {}. The user sees that you pointed here, with your note; esc takes them back to where they were.", selected(v))),
                Err(why) => no(why),
            }
        }
        "answer" => keep(views, at, args),
        other => no(format!("unknown tool: {other}")),
    }
}

fn node(v: &View, n: usize) -> String {
    format!("box {} \"{}\"", v.d.nodes[n].id, v.d.nodes[n].label)
}

fn edge(v: &View, n: usize) -> String {
    let e = &v.d.edges[n];
    format!("line {}: {} → {} \"{}\"", e.key, v.d.nodes[e.from].id, v.d.nodes[e.to].id, e.label)
}

fn selected(v: &View) -> String {
    match v.place() {
        Place::Whole => "the whole diagram".into(),
        Place::Node(n) => node(v, n),
        Place::Edge(n) => edge(v, n),
    }
}

/// The id of a box or line. With neither, the place being viewed now.
fn place(v: &View, args: &Value) -> Result<Place, String> {
    if let Some(id) = args["box"].as_str() {
        return v.d.nodes.iter().position(|n| n.id == id).map(Place::Node).ok_or(format!("No box with id {id:?}. The diagram tool lists the ids."));
    }
    if let Some(key) = args["line"].as_str() {
        return v.d.edges.iter().position(|e| e.key == key).map(Place::Edge).ok_or(format!("No line with id {key:?}. The diagram tool lists the ids."));
    }
    Ok(v.place())
}

fn target(v: &View, args: &Value) -> Result<Target, String> {
    if ["box", "line", "view"].iter().filter(|k| !args[**k].is_null()).count() != 1 {
        return Err("Give exactly one of box, line or view.".into());
    }
    if !args["view"].is_null() {
        let views = v.d.views.len();
        return match args["view"].as_u64() {
            Some(n) if n >= 1 && n as usize <= views => Ok(Target::View(n as usize - 1)),
            _ => Err(format!("view is a number from 1 to {views} (the diagram has {views} views).")),
        };
    }
    match (place(v, args)?, &args["source"]) {
        (Place::Node(n), Value::Null) => Ok(Target::Node(n)),
        (Place::Node(n), s) => {
            let count = v.d.sources.get(&n).map_or(0, Vec::len);
            match s.as_u64() {
                Some(k) if k >= 1 && k as usize <= count => Ok(Target::Code(n, k as usize - 1)),
                _ => Err(format!("{} has {count} sources; source is a number from 1 to {count}.", node(v, n))),
            }
        }
        (Place::Edge(n), Value::Null) => Ok(Target::Edge(n)),
        _ => Err("source goes with box (the code a box cites).".into()),
    }
}

/// Keeps a conversation's answer attached to a place. Same shape as a question asked with ?, marked as coming from the conversation.
/// If a question was sent from the screen to the conversation (by id, or the same waiting question at the same place),
/// it goes into that. The same id coming twice replaces it.
/// The id is looked up in every tab (the user may have moved to another one since asking).
fn keep(views: &mut [View], at: usize, args: &Value) -> Value {
    let (q, a) = (flat(args["question"].as_str().unwrap_or("")), clean(args["answer"].as_str().unwrap_or("")).replace('`', "").trim().to_string());
    if q.is_empty() || a.is_empty() {
        return no("Both question and answer are needed.");
    }
    let waiting = |t: &Talk| !t.gone && !t.done && t.sent.is_some();
    let id = args["id"].as_str().filter(|s| !s.is_empty());
    let sent = id.and_then(|id| views.iter().enumerate().find_map(|(i, v)| v.talk.iter().position(|t| t.sent.as_deref() == Some(id)).map(|n| (i, n))));
    let (i, n) = match sent {
        // Deleted: attach nothing, and keep the agent from retrying without id (that would land on the current place)
        Some((i, n)) if views[i].talk[n].gone => {
            return ok("Not attached: the user deleted that question in diagwalk. Don't call answer for it again (not even without id); the answer in the conversation is enough.".into());
        }
        // Found by id: the place is where it was sent from (even if box or line differ)
        Some(found) => found,
        None => {
            let v = &mut views[at];
            let place = match place(v, args) {
                Ok(p) => p,
                Err(why) => return no(why),
            };
            match v.talk.iter().position(|t| waiting(t) && t.place == place && flat(&t.q) == q) {
                Some(n) => (at, n),
                None => {
                    v.talk.push(Talk { chat: true, ..Talk::new(place, None, None, q) });
                    (at, v.talk.len() - 1)
                }
            }
        }
    };
    let v = &mut views[i];
    let t = &mut v.talk[n];
    // A real answer clears a failed send (it may have arrived after all)
    (t.a, t.done, t.failed) = (a, true, false);
    let place = t.place;
    v.latest = Some(n);
    let name = talk::name(&v.d, place);
    v.say = if ja() { format!("会話からの答えが付いた：{name}") } else { format!("An answer from the conversation was added: {name}") };
    // Saved at once, so a crash doesn't lose it. If that fails, the main loop tries again (dirty)
    let saved = match finish::keep(v, false) {
        Ok(()) => String::new(),
        Err(e) => {
            // Not when another window holds the folder: the loop would wait for it again at once
            if e.kind() != std::io::ErrorKind::WouldBlock {
                v.dirty = true;
            }
            format!(" It couldn't be saved yet ({e}); diagwalk tries again with the next change, and when it closes.")
        }
    };
    let at = match place {
        Place::Whole => "the whole diagram".into(),
        Place::Node(n) => node(v, n),
        Place::Edge(n) => edge(v, n),
    };
    ok(format!("Attached to {at}. The user sees it in the side pane when that place is selected, and can pick its sentences with t.{saved}"))
}

fn mode(v: &View) -> String {
    let n = v.d.edges.len();
    match &v.mode {
        Mode::Play if v.serial => format!("{} step {}/{n}", if v.play { "playing, at" } else { "paused at" }, v.now().0 + 1),
        Mode::Play => (if v.play { "playing the whole diagram" } else { "paused on the whole diagram" }).into(),
        Mode::Near => "a box and what it connects to directly".into(),
        Mode::Reach(Way::Up) => "upstream: what leads to the selected box".into(),
        Mode::Reach(Way::Down) => "downstream: where the selected box leads".into(),
        Mode::Route(a, None) => format!("picking where a route from {} goes", node(v, *a)),
        Mode::Route(a, Some(b)) => format!("the route from {} to {}", node(v, *a), node(v, *b)),
        Mode::Step(s) => format!("stepping through the lines, at {}/{n}", s + 1),
        Mode::View(i) => format!("view {}/{}: \"{}\" ({})", i + 1, v.d.views.len(), v.d.views[*i].label, flat(&v.d.views[*i].note)),
        Mode::Found(list, what) => format!("{} boxes found ({what})", list.len()),
    }
}

/// What's on the screen now.
fn look(views: &[View], at: usize, summing: bool) -> String {
    let v = &views[at];
    let mut out = format!("diagram: \"{}\" ({})\n", v.d.title, v.page.display());
    if views.len() > 1 {
        let others: Vec<String> = views.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, w)| format!("\"{}\"", w.d.title)).collect();
        out += &format!("tab {}/{} (other tabs: {})\n", at + 1, views.len(), others.join(", "));
    }
    if summing {
        out += "over the diagram: the Q summary (the wrap-up draft) is open\n";
    }
    if v.help {
        out += "over the diagram: the key help is open\n";
    }
    out += &format!("mode: {}\n", mode(v));
    if let Some(list) = v.named() {
        let names: Vec<String> = list.iter().map(|&n| node(v, n)).collect();
        out += &format!("lit up: the boxes named in the answer: {}\n", names.join(", "));
    }
    out += &format!("selected: {}\n", selected(v));
    if let Place::Node(n) = v.place() {
        let b = &v.d.nodes[n];
        for (what, s) in [("sublabel", &b.sub), ("kind", &b.kind)].into_iter().filter(|s| !s.1.is_empty()) {
            out += &format!("  {what}: {s}\n");
        }
    }
    let change = match v.place() {
        Place::Node(n) => v.d.nodes[n].change,
        Place::Edge(n) => v.d.edges[n].change,
        Place::Whole => None,
    };
    if let Some(c) = change {
        out += &format!("  change: {}\n", c.name());
    }
    if let Some((nodes, edges)) = v.lit() {
        let ids: Vec<&str> = nodes.iter().map(|&n| v.d.nodes[n].id.as_str()).collect();
        let keys: Vec<&str> = edges.iter().map(|&n| v.d.edges[n].key.as_str()).collect();
        out += &format!("highlighted: boxes {}; lines {}\n", ids.join(", "), if keys.is_empty() { "none".into() } else { keys.join(", ") });
    }
    if let Some((_, note)) = &v.pointed {
        out += &format!("pointed: you pointed here{}; esc takes the user back to where they were\n", if note.is_empty() { String::new() } else { format!(" (note: {note})") });
    }
    if let Some(c) = &v.code
        && let Some(s) = v.d.sources.get(&v.at).and_then(|l| l.get(c.source)) {
            let rev = v.d.rev_of(v.at).unwrap_or("");
            let count = v.d.sources.get(&v.at).map_or(0, Vec::len);
            let since = if v.changed.contains(&s.path) { "; the file has changed since" } else { "" };
            let version = if c.now { "as it is now in the working tree, not at the diagram's revision (the cited line may have moved)".to_string() } else { format!("at revision {}{since}", &rev[..rev.len().min(12)]) };
            out += &format!("code open: {}:{} (source {}/{count} of {}: {}) {version}\n", s.path, s.line, c.source + 1, node(v, v.at), s.label);
            match &c.lines {
                Ok(lines) => {
                    let end = (c.top + v.seen.code_rows.max(1)).min(lines.len());
                    out += &format!("visible lines {}-{end} (> is the cited line):\n", c.top + 1);
                    for (i, l) in lines.iter().enumerate().take(end).skip(c.top) {
                        out += &format!("{}{:>5} | {l}\n", if i + 1 == c.line { '>' } else { ' ' }, i + 1);
                    }
                }
                Err(why) => out += &format!("(no code shown: {why})\n"),
            }
        }
    match &v.typing {
        Some(('/', s)) => out += &format!("typing: a search: \"{s}\"\n"),
        Some((c, s)) if *c == chat() => out += &format!("typing: a question about the selected place, to send to this conversation: \"{s}\"\n"),
        Some((c, s)) => out += &format!("typing: a {}question about the selected place: \"{s}\"\n", if *c == deep() { "deep " } else { "" }),
        None => {}
    }
    // A pick hidden behind open code isn't shown, so don't report it
    if let Some((n, s)) = v.focus.filter(|f| v.items().contains(f)) {
        let t = &v.talk[n];
        let what = if s == 0 { format!("the question \"{}\"", t.q) } else { format!("the sentence \"{}\"", t.sentences().get(s - 1).cloned().unwrap_or_default()) };
        out += &format!("picked in the side pane: {what}\n");
    }
    let here = v.place();
    let thread = talk::thread(&v.talk, here);
    if !thread.is_empty() {
        out += &format!("Q&A at this place ({}):\n", thread.len());
        for (i, depth) in thread {
            let t = &v.talk[i];
            let pad = "  ".repeat(depth + 1);
            if let Some(quote) = t.parent.and_then(|(p, s)| v.talk[p].sentences().get(s).cloned()) {
                out += &format!("{pad}(about \"{quote}\")\n");
            }
            let tag = if t.chat { " (from the conversation)" } else if t.deep { " (deep: read the code)" } else { "" };
            let a = match (&t.sent, t.done) {
                // No answer came: a says why, which isn't an answer
                _ if t.failed => format!("(failed: {})", t.a.replace('\n', " ")),
                (_, true) => t.a.replace('\n', " "),
                (Some(id), false) => format!("(sent to this conversation as {MARK} {id}; waiting for your answer)"),
                (None, false) => "(waiting for the answer)".into(),
            };
            out += &format!("{pad}Q{tag}: {}\n{pad}A: {a}\n", t.q);
        }
    }
    let others: Vec<Place> = talk::places(&v.talk).into_iter().filter(|&p| p != here).collect();
    if !others.is_empty() {
        let n: usize = others.iter().map(|&p| talk::count(&v.talk, p).0).sum();
        out += &format!("Q&A elsewhere: {n} at {} other places\n", others.len());
    }
    out
}

/// The whole diagram: boxes, lines, views, sources. The ids work for show and answer.
fn diagram(v: &View) -> String {
    let mut out = format!("diagram: \"{}\" ({})\n", v.d.title, v.page.display());
    if let Some(rev) = &v.d.rev {
        out += &format!("code: revision {rev}{}\n", v.repo.as_ref().map_or(String::new(), |r| format!(" of {}", r.display())));
    }
    if v.d.marked() {
        out += "changes: a box or line ends with what the pull request did to it: (added), (modified), (removed)\n";
    }
    let change = |c: Option<crate::svg::Change>| c.map_or(String::new(), |c| format!(" ({})", c.name()));
    out += "boxes (id \"label\" sublabel [kind]), with the code each cites (source n):\n";
    let unsourced = v.d.unsourced();
    for (n, b) in v.d.nodes.iter().enumerate() {
        let sub = if b.sub.is_empty() { String::new() } else { format!(" {}", b.sub) };
        let kind = if b.kind.is_empty() { String::new() } else { format!(" [{}]", b.kind) };
        out += &format!("  {} \"{}\"{sub}{kind}{}\n", b.id, b.label, change(b.change));
        for (k, s) in v.d.sources.get(&n).into_iter().flatten().enumerate() {
            let since = if v.changed.contains(&s.path) { " (the file has changed since the revision)" } else { "" };
            out += &format!("    source {}: {}:{} {}{since}\n", k + 1, s.path, s.line, s.label);
        }
        if unsourced.contains(&n) {
            out += "    no source: it cites no code\n";
        }
    }
    out += "lines (id: from → to \"label\"), in the order they happen:\n";
    for n in 0..v.d.edges.len() {
        out += &format!("  {}{}\n", edge(v, n).trim_start_matches("line "), change(v.d.edges[n].change));
    }
    if !v.d.views.is_empty() {
        out += "views (number \"label\": note [boxes]):\n";
        for (i, w) in v.d.views.iter().enumerate() {
            let ids: Vec<&str> = w.focus.iter().map(|&n| v.d.nodes[n].id.as_str()).collect();
            out += &format!("  {} \"{}\": {} [{}]\n", i + 1, w.label, flat(&w.note), ids.join(", "));
        }
    }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::view::tests::{press, view};
    use std::os::unix::fs::PermissionsExt;

    /// A folder per test (socket names are limited to 104 bytes, so keep it short).
    pub fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Waits until a dead socket (only the file left) refuses connections.
    /// When another test starts a child, the child may hold the socket until exec.
    pub fn dead(sock: &Path) {
        for _ in 0..100 {
            if UnixStream::connect(sock).is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{} still accepts", sock.display());
    }

    fn call(views: &mut [View], tool: &str, args: Value) -> (bool, String) {
        let r = answer(views, 0, false, &json!({"tool": tool, "args": args}));
        (r["ok"] == true, r["text"].as_str().unwrap().to_string())
    }

    #[test]
    fn a_tool_goes_through_the_socket_to_the_window_and_back() {
        let dir = tmp("link");
        let run = dir.join("run");
        let mut views = vec![view()];
        views[0].conversation = Some("s1".into());
        let link = open(&run, hello(&views)).unwrap();
        assert_eq!(std::fs::metadata(&run).unwrap().permissions().mode() & 0o777, 0o700, "only the user can get in");
        let sock = run.join(format!("{}.sock", std::process::id()));
        assert!(sock.exists());
        // The agent's side (MCP) on another thread. The window's side takes requests and answers on this thread
        let input = [
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"diagram","arguments":{"session":"s1"}}}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"show","arguments":{"line":"bc","note":"ここで書く"}}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"look","arguments":{}}}"#,
        ]
        .join("\n");
        let agent = {
            let run = run.clone();
            std::thread::spawn(move || {
                let mut out = vec![];
                crate::mcp::run(input.as_bytes(), &mut out, &run, &[], None, "codex").unwrap();
                String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).collect::<Vec<_>>()
            })
        };
        for _ in 0..3 {
            let ask = link.rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(!ask.late());
            ask.reply.send(answer(&mut views, 0, false, &ask.req)).unwrap();
        }
        let out = agent.join().unwrap();
        let text = |i: usize| out[i]["result"]["content"][0]["text"].as_str().unwrap().to_string();
        assert!(out.iter().all(|r| r["result"]["isError"] == false), "{out:?}");
        // The ids diagram prints can be pointed at as they are
        assert!(text(0).contains("  b \"B\" [backend]\n") && text(0).contains("  bc: b → c \"書く\"\n"), "{}", text(0));
        assert_eq!(views[0].place(), Place::Edge(1));
        assert!(text(2).contains("selected: line bc: b → c \"書く\"") && text(2).contains("pointed: you pointed here (note: ここで書く)"), "{}", text(2));
        drop(link);
        assert!(!sock.exists(), "no socket left after it ends");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_diagram_tells_the_agent_which_boxes_cite_no_code() {
        let mut v = view();
        assert!(!diagram(&v).contains("no source"), "not about code");
        v.d.rev = Some("r".into());
        v.d.sources.insert(1, vec![crate::svg::Source { path: "a.rs".into(), line: 1, label: "x".into() }]);
        let s = diagram(&v);
        assert!(s.contains("  a \"待ち受け\" [backend]\n    no source: it cites no code\n") && s.contains("    source 1: a.rs:1 x\n  c ") && s.matches("no source").count() == 2, "{s}");
        // A cited file changed since the revision is marked, here and where its code is open
        v.changed.insert("a.rs".into());
        assert!(diagram(&v).contains("    source 1: a.rs:1 x (the file has changed since the revision)\n"));
        v.at = 1;
        v.code = Some(crate::view::CodeView { source: 0, lines: Ok(vec![]), line: 1, top: 0, g: false, now: false });
        assert!(look(&[v], 0, false).contains("at revision r; the file has changed since\n"));
    }

    #[test]
    fn the_agent_is_told_what_a_pull_request_did_to_a_box_or_line() {
        let mut views = [view()];
        assert!(!diagram(&views[0]).contains("change") && !look(&views, 0, false).contains("change"), "no marks: nothing said");
        (views[0].d.nodes[1].change, views[0].d.edges[1].change) = (Some(crate::svg::Change::Removed), Some(crate::svg::Change::Added));
        let s = diagram(&views[0]);
        assert!(s.contains("changes: ") && s.contains("  a \"待ち受け\" [backend]\n") && s.contains("  b \"B\" [backend] (removed)\n") && s.contains("  bc: b → c \"書く\" (added)\n") && s.contains("  ba: b → a \"返す\"\n"), "{s}");
        press(&mut views[0], "→");
        let s = look(&views, 0, false);
        assert!(s.contains("selected: box b \"B\"\n  kind: backend\n  change: removed\n"), "{s}");
        views[0].point(Target::Edge(1), "").unwrap();
        let s = look(&views, 0, false);
        assert!(s.contains("selected: line bc: b → c \"書く\"\n  change: added\n"), "{s}");
        // The removed box's code is open at the merge-base, and look says so
        let v = &mut views[0];
        (v.d.rev, v.d.base, v.at) = (Some("0123456789abcdef".into()), Some("fedcba9876543210".into()), 1);
        v.d.sources.insert(1, vec![crate::svg::Source { path: "b.rs".into(), line: 1, label: String::new() }]);
        v.code = Some(crate::view::CodeView { source: 0, lines: Ok(vec![]), line: 1, top: 0, g: false, now: false });
        let s = look(&views, 0, false);
        assert!(s.contains("code open: b.rs:1 ") && s.contains(" at revision fedcba987654\n"), "{s}");
    }

    #[test]
    fn what_the_window_was_too_busy_for_is_not_done_later() {
        let dir = tmp("late");
        let link = listen(dir.join("1.sock"), json!({}), None).unwrap();
        let ask = |q: &str| {
            let (sock, req) = (dir.join("1.sock"), json!({"tool": "answer", "args": {"question": q, "answer": "a"}}));
            std::thread::spawn(move || crate::mcp::send(&sock, &req, Duration::from_secs(10)).unwrap()["text"].as_str().unwrap().to_string())
        };
        let (idle, slow) = (ask("idle"), ask("slow"));
        let mut asks: Vec<Ask> = (0..2).map(|_| link.rx.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
        asks.sort_by_key(|a| a.req["args"]["question"] == "slow");
        // "slow" is taken just before the thread would give up, and takes a while: its real answer comes back, not "busy"
        std::thread::sleep(WAIT - Duration::from_millis(300));
        assert!(!asks[1].late());
        std::thread::sleep(Duration::from_millis(600));
        asks[1].reply.send(ok("done".into())).unwrap();
        assert_eq!(slow.join().unwrap(), "done");
        assert!(idle.join().unwrap().contains("手を離せない"));
        // Even when the main loop comes back, it no longer takes effect (it would double up when the agent retries)
        assert!(asks[0].late());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_closed_link_lets_go_of_its_listener() {
        let dir = tmp("close");
        let link = listen(dir.join("1.sock"), json!({}), None).unwrap();
        // a second name for the same socket: it still connects as long as anyone listens
        std::fs::hard_link(dir.join("1.sock"), dir.join("2.sock")).unwrap();
        drop(UnixStream::connect(dir.join("2.sock")).unwrap());
        drop(link);
        assert!(!dir.join("1.sock").exists());
        dead(&dir.join("2.sock"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_keyed_link_writes_its_key_once_its_socket_is_new() {
        let run = tmp("key").join("relay");
        std::fs::create_dir_all(&run).unwrap();
        // Left by an earlier process with this pid: a dead socket and its key
        let sock = run.join(format!("{}.sock", std::process::id()));
        drop(UnixListener::bind(&sock).unwrap());
        std::fs::write(sock.with_extension("key"), "old").unwrap();
        let link = open_keyed(&run, json!({"session": "s1"})).unwrap();
        // A window that saw the dead socket removes it and its key only while the socket is still the dead one.
        // A key written before the new socket could be removed that way, leaving the relay without one
        let time = |p: &Path| std::fs::metadata(p).unwrap().modified().unwrap();
        assert!(time(&sock.with_extension("key")) >= time(&sock), "the key is written after the socket is bound");
        let key = key_of(&sock).unwrap();
        assert_eq!((key.len(), std::fs::metadata(sock.with_extension("key")).unwrap().permissions().mode() & 0o777), (32, 0o600));
        let hello = crate::mcp::send(&sock, &json!({"tool": "hello", "key": key}), Duration::from_secs(5)).unwrap();
        assert_eq!(hello["session"], "s1");
        drop(link);
        assert!(!sock.exists() && !sock.with_extension("key").exists());
        std::fs::remove_dir_all(run.parent().unwrap()).unwrap();
    }

    #[test]
    fn look_says_what_is_on_the_screen() {
        let mut v = view();
        v.d.sources.insert(1, vec![crate::svg::Source { path: "src/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.d.rev = Some("0123456789abcdef".into());
        v.talk.push(crate::view::tests::said(Place::Node(1), None, "前の問", "前の答。次の文。"));
        v.talk.push(crate::view::tests::said(Place::Node(2), None, "よその問", "よその答"));
        press(&mut v, "→u");
        v.code = Some(crate::view::CodeView { source: 0, lines: Ok((1..=40).map(|i| format!("line{i}")).collect()), line: 3, top: 1, g: false, now: false });
        v.seen.code_rows = 5;
        press(&mut v, "?なに");
        let mut views = [v];
        let s = look(&views, 0, true);
        for part in [
            "mode: upstream",
            "selected: box b \"B\"",
            "highlighted: boxes a, b; lines ab, ba",
            "code open: src/b.rs:3 (source 1/1 of box b \"B\": 根拠) at revision 0123456789ab",
            "visible lines 2-6",
            ">    3 | line3",
            "     6 | line6",
            "typing: a question about the selected place: \"なに\"",
            "Q&A at this place (1):\n  Q: 前の問\n  A: 前の答。次の文。",
            "Q&A elsewhere: 1 at 1 other places",
            "the Q summary",
        ] {
            assert!(s.contains(part), "{part}\n{s}");
        }
        assert!(!s.contains("line7") && !s.contains("よその"), "{s}");
        views[0].code.as_mut().unwrap().now = true;
        assert!(look(&views, 0, true).contains("code open: src/b.rs:3 (source 1/1 of box b \"B\": 根拠) as it is now in the working tree, not at the diagram's revision"));
        views[0].code.as_mut().unwrap().now = false;
        // Doesn't move while typing. Nor during Q's summary
        let (ok, why) = call(&mut views, "show", json!({"box": "a"}));
        assert!(!ok && why.contains("質問を打っている") && views[0].at == 1, "{why}");
        press(&mut views[0], "\x1b\x1b");
        let r = answer(&mut views, 0, true, &json!({"tool": "show", "args": {"box": "a"}}));
        assert!(r["ok"] == false && r["text"].as_str().unwrap().contains("Q のまとめ"));
    }

    #[test]
    fn look_names_lit_boxes_and_only_picks_that_are_shown() {
        let mut v = view();
        (v.d.nodes[0].label, v.d.nodes[2].label) = ("Alpha".into(), "Gamma".into());
        v.talk.push(crate::view::tests::said(Place::Node(1), None, "問", "Alpha と Gamma が要る。"));
        v.talk.push(crate::view::tests::said(Place::Node(2), None, "よその問", "よその答"));
        press(&mut v, "→ta");
        assert!(v.named().is_some(), "{}", v.say);
        let mut views = [v];
        let s = look(&views, 0, false);
        assert!(s.contains("lit up: the boxes named in the answer: box a \"Alpha\", box c \"Gamma\""), "{s}");
        assert!(s.contains("picked in the side pane"), "{s}");
        // A pick that isn't in the side pane (behind open code, or at another place) isn't reported
        views[0].focus = Some((1, 0));
        assert!(!look(&views, 0, false).contains("picked in the side pane"));
    }

    #[test]
    fn show_takes_only_what_is_there() {
        let mut views = [view()];
        views[0].d.sources.insert(0, vec![crate::svg::Source { path: "f.rs".into(), line: 3, label: String::new() }]);
        for (args, why) in [
            (json!({}), "exactly one"),
            (json!({"box": "a", "line": "ab"}), "exactly one"),
            (json!({"box": "nobody"}), "No box with id \"nobody\""),
            (json!({"line": "zz"}), "No line"),
            (json!({"view": 1}), "from 1 to 0"),
            (json!({"box": "a", "source": 2}), "has 1 sources"),
            (json!({"line": "ab", "source": 1}), "source goes with box"),
        ] {
            let (ok, text) = call(&mut views, "show", args.clone());
            assert!(!ok && text.contains(why), "{args} {text}");
            assert!(views[0].pointed.is_none(), "{args}");
        }
        assert!(call(&mut views, "show", json!({"box": "a", "source": 1})).0);
        assert!(views[0].code.as_ref().is_some_and(|c| c.source == 0) && views[0].at == 0);
    }

    /// Waits for a request taken on the window's side (a tell that reached the relay).
    fn told(relay: &Link) -> Ask {
        relay.rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    /// Types only after checking that ? then tab twice switched to chat (sending to the conversation beside).
    /// Pressing Enter before that would make it an ordinary ? and start a real agent.
    fn ask_chat(v: &mut View, keys: &str) {
        press(v, "?\t\t");
        assert_eq!(v.typing.as_ref().map(|t| t.0), Some(chat()), "{}", v.say);
        press(v, keys);
    }

    /// Runs listen until the result of sending comes back.
    fn settle(v: &mut View, until: impl Fn(&View) -> bool) {
        for _ in 0..500 {
            v.listen();
            if until(v) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("didn't settle: {}", v.say);
    }

    #[test]
    fn a_question_sent_to_the_conversation_waits_there_and_is_filled_by_its_answer() {
        let dir = tmp("sent");
        let relays = dir.join("relay");
        std::fs::create_dir_all(&relays).unwrap();
        let mut views = [view()];
        views[0].page = dir.join("a.html");
        (views[0].conversation, views[0].relays) = (Some("s1".into()), relays.clone());
        let relay = listen(relays.join("1.sock"), json!({"session": "s1"}), None).unwrap();
        press(&mut views[0], "→");
        ask_chat(&mut views[0], "なぜ？\n");
        assert!(views[0].typing.is_none() && views[0].say.contains("隣の会話に送った"), "{}", views[0].say);
        let ask = told(&relay);
        let text = ask.req["text"].as_str().unwrap().to_string();
        let id = views[0].talk[0].sent.clone().unwrap();
        for part in [format!("[diagwalk] {id}\n"), "box \"b\"、id".into(), format!("id \"{id}\"、session \"s1\""), "SendMessage では返さない".into(), "日本語で答える".into(), "場所：箱 b「B」".into(), "質問：なぜ？".into()] {
            assert!(text.contains(&part), "{part}\n{text}");
        }
        ask.reply.send(json!({"ok": true, "text": "sent"})).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        views[0].listen();
        let t = &views[0].talk[0];
        assert_eq!((t.place, t.chat, t.done, t.gone), (Place::Node(1), true, false, false));
        // look shows the waiting id
        assert!(look(&views, 0, false).contains(&format!("A: (sent to this conversation as [diagwalk] {id}; waiting for your answer)")));
        // Not saved while waiting (like a ? answer still arriving)
        crate::finish::keep(&views[0], false).unwrap();
        assert!(!dir.join("a.talk.json").exists());
        // Found by id: goes into the waiting question even with a different box (not added on top)
        let (ok, said) = call(&mut views, "answer", json!({"question": "なぜ？（言い換え）", "answer": "B が待つから。", "box": "c", "id": id}));
        assert!(ok && said.contains("Attached to box b"), "{said}");
        let t = &views[0].talk;
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].q.as_str(), t[0].a.as_str(), t[0].done), ("なぜ？", "B が待つから。", true));
        // The same id again (a retry and such) replaces it, not added on top
        assert!(call(&mut views, "answer", json!({"question": "なぜ？", "answer": "B が待つから。直した。", "id": id})).0);
        assert_eq!((views[0].talk.len(), views[0].talk[0].a.as_str()), (1, "B が待つから。直した。"));
        views[0].talk[0].a = "B が待つから。".into();
        // Without an id, the same question at the same place still gets it. Otherwise it's attached as new
        ask_chat(&mut views[0], "どこ？\n");
        told(&relay).reply.send(json!({"ok": true})).unwrap();
        assert!(call(&mut views, "answer", json!({"question": "どこ？", "answer": "b.rs です。", "box": "b"})).0);
        assert!(call(&mut views, "answer", json!({"question": "どこ？", "answer": "二度目。", "box": "b", "id": "nobody"})).0);
        let got: Vec<_> = views[0].talk.iter().map(|t| (t.q.as_str(), t.a.as_str(), t.chat)).collect();
        assert_eq!(got, [("なぜ？", "B が待つから。", true), ("どこ？", "b.rs です。", true), ("どこ？", "二度目。", true)]);
        let saved = talk::load(&views[0].d, &serde_json::from_str(&std::fs::read_to_string(dir.join("a.talk.json")).unwrap()).unwrap());
        assert_eq!(saved.iter().map(|t| (t.place, t.q.as_str(), t.a.as_str(), t.chat)).collect::<Vec<_>>(), [(Place::Node(1), "なぜ？", "B が待つから。", true), (Place::Node(1), "どこ？", "b.rs です。", true), (Place::Node(1), "どこ？", "二度目。", true)]);
        // If it couldn't be sent, remove the waiting mark and say why
        ask_chat(&mut views[0], "届かない\n");
        told(&relay).reply.send(json!({"ok": false, "text": "受信箱がない"})).unwrap();
        settle(&mut views[0], |v| v.talk[3].failed);
        assert!(views[0].say.contains("「届かない」を会話に送れなかった：受信箱がない"), "{}", views[0].say);
        // If the answer comes after all, it fills the question and clears the failed mark
        let id = views[0].talk[3].sent.clone().unwrap();
        assert!(call(&mut views, "answer", json!({"question": "届かない", "answer": "届いていた。", "id": id})).0);
        assert_eq!((views[0].talk[3].a.as_str(), views[0].talk[3].failed), ("届いていた。", false));
        // Another window holds the folder: not saved yet, and not tried again at once (it would wait again)
        let held = crate::finish::lock(&views[0].page, false).unwrap().unwrap();
        views[0].dirty = false;
        let (ok, said) = call(&mut views, "answer", json!({"question": "新しい", "answer": "x", "box": "b"}));
        assert!(ok && said.contains("couldn't be saved yet") && !views[0].dirty, "{said}");
        drop(held);
        // Once the relay is gone, chat isn't offered any more
        drop(relay);
        press(&mut views[0], "?\t\t");
        assert_eq!(views[0].typing.as_ref().unwrap().0, '?');
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_answer_finds_its_question_in_any_tab_and_a_deleted_one_takes_nothing() {
        let dir = tmp("tabs");
        let relays = dir.join("relay");
        std::fs::create_dir_all(&relays).unwrap();
        let mut views = [view(), view()];
        for (v, name) in views.iter_mut().zip(["a", "b"]) {
            (v.conversation, v.relays, v.page) = (Some("s1".into()), relays.clone(), dir.join(format!("{name}.html")));
        }
        let relay = listen(relays.join("1.sock"), json!({"session": "s1"}), None).unwrap();
        press(&mut views[0], "→");
        for q in ["なぜ？\n", "消す\n"] {
            ask_chat(&mut views[0], q);
            told(&relay).reply.send(json!({"ok": true})).unwrap();
        }
        let ids: Vec<String> = views[0].talk.iter().map(|t| t.sent.clone().unwrap()).collect();
        // the user has moved to the second tab (at = 1) when the answer comes
        let r = answer(&mut views, 1, false, &json!({"tool": "answer", "args": {"question": "なぜ？", "answer": "B が待つから。", "box": "b", "id": ids[0]}}));
        assert_eq!(r["ok"], true, "{r}");
        assert!(views[1].talk.is_empty(), "nothing lands on the tab the user is looking at");
        assert_eq!((views[0].talk[0].a.as_str(), views[0].talk[0].done), ("B が待つから。", true));
        assert!(dir.join("a.talk.json").exists() && !dir.join("b.talk.json").exists());
        // the user deleted the second question: its answer attaches nowhere
        talk::remove(&mut views[0].talk, 1);
        for at in [0, 1] {
            let r = answer(&mut views, at, false, &json!({"tool": "answer", "args": {"question": "消す", "answer": "x", "id": ids[1]}}));
            assert!(r["text"].as_str().unwrap().contains("deleted"), "{r}");
        }
        assert_eq!((views[0].talk.len(), views[1].talk.len(), views[0].talk[1].done), (2, 0, false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_question_says_so_and_a_late_answer_still_fills_it() {
        let dir = tmp("failed");
        let mut views = [view()];
        // No folder there, so saving fails
        views[0].page = dir.join("gone/a.html");
        // As reopened from the talk file: failed to send, why as its answer, and the id it was sent with
        let why = "会話に送れなかった：会話が閉じている";
        views[0].talk.push(Talk { done: true, failed: true, chat: true, sent: Some("0badf00d".into()), a: why.into(), ..Talk::new(Place::Node(1), None, None, "届いた？".into()) });
        press(&mut views[0], "→");
        let s = look(&views, 0, false);
        assert!(s.contains(&format!("  Q (from the conversation): 届いた？\n  A: (failed: {why})\n")), "not shown as its answer\n{s}");
        let (ok, said) = call(&mut views, "answer", json!({"question": "届いた？", "answer": "届いていた。", "id": "0badf00d"}));
        assert!(ok && said.contains("couldn't be saved yet"), "{said}");
        assert!(views[0].dirty, "the main loop tries to save it again");
        let t = &views[0].talk;
        assert_eq!((t.len(), t[0].a.as_str(), t[0].done, t[0].failed), (1, "届いていた。", true, false));
        assert!(look(&views, 0, false).contains("  A: 届いていた。\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_codex_conversation_is_asked_only_while_its_diagwalk_mcp_is_running() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("codex");
        // Stands in for codex: appends the arguments it got
        let (codex, args) = (dir.join("codex"), dir.join("codex.args"));
        std::fs::write(&codex, "#!/bin/sh\nprintf '%s\\n' \"$@\" >> \"$0.args\"\n").unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut views = [view(), view()];
        for (v, id) in views.iter_mut().zip(["t1", "t2"]) {
            (v.conversation, v.relays) = (Some(id.into()), dir.join("run/relay"));
        }
        let tab = |v: &mut View| {
            press(v, "?\t\t");
            let mark = v.typing.as_ref().unwrap().0;
            press(v, "\x1b");
            mark
        };
        assert_eq!(tab(&mut views[0]), '?');
        // A request merely coming from that conversation doesn't offer chat (put into a closed conversation, it would act the next time it's opened)
        answer(&mut views, 0, false, &json!({"tool": "look", "args": {}, "thread": "t1"}));
        assert_eq!(tab(&mut views[0]), '?');
        // Only while that conversation's diagwalk mcp has the relay open. Only for diagrams opened in that conversation
        let relay = crate::chat::relay(&dir.join("run"), "t1".into(), crate::chat::To::Codex(codex.display().to_string())).unwrap();
        assert_eq!((tab(&mut views[0]), tab(&mut views[1])), (crate::view::chat(), '?'));
        press(&mut views[0], "?\tなに");
        assert!(look(&views, 0, false).contains("typing: a deep question"));
        press(&mut views[0], "\t");
        assert!(look(&views, 0, false).contains("typing: a question about the selected place, to send to this conversation: \"なに\""));
        press(&mut views[0], "\n");
        settle(&mut views[0], |_| std::fs::read_to_string(&args).is_ok_and(|s| s.ends_with("なに\n")));
        assert!(std::fs::read_to_string(&args).unwrap().starts_with(&format!("queue\n--thread=t1\n--message\n{MARK} ")));
        // If the conversation closes while typing, don't send; say it couldn't be sent
        ask_chat(&mut views[0], "閉じたあと");
        drop(relay);
        press(&mut views[0], "\n");
        settle(&mut views[0], |v| v.talk.last().is_some_and(|t| t.failed));
        assert!(views[0].say.contains("「閉じたあと」を会話に送れなかった：会話が閉じている"), "{}", views[0].say);
        assert!(!std::fs::read_to_string(&args).unwrap().contains("閉じたあと"), "nothing is put into a closed conversation");
        assert_eq!(tab(&mut views[0]), '?');
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_question_that_may_not_have_arrived_keeps_waiting_for_its_answer() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("maybe");
        // A codex that never finishes
        let codex = dir.join("codex");
        std::fs::write(&codex, "#!/bin/sh\nexec sleep 5\n").unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut views = [view()];
        views[0].page = dir.join("a.html");
        (views[0].conversation, views[0].relays) = (Some("t1".into()), dir.join("run/relay"));
        let _relay = crate::chat::relay(&dir.join("run"), "t1".into(), crate::chat::To::Codex(codex.display().to_string())).unwrap();
        ask_chat(&mut views[0], "届いた？\n");
        settle(&mut views[0], |v| !v.say.contains("隣の会話に送った"));
        assert!(views[0].say.contains("「届いた？」が会話に届いたか分からない：codex queue が間に合わなかった"), "{}", views[0].say);
        // If it arrived, an answer will come, so the waiting mark stays (arriving after removal would double up with a retry)
        let t = &views[0].talk[0];
        assert_eq!((t.gone, t.done, t.chat), (false, false, true));
        let id = t.sent.clone().unwrap();
        assert!(call(&mut views, "answer", json!({"question": "届いた？", "answer": "届いた。", "id": id})).0);
        assert_eq!((views[0].talk.len(), views[0].talk[0].done), (1, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_answer_from_the_conversation_is_kept_with_the_diagram() {
        let dir = tmp("answer");
        let mut views = [view()];
        views[0].page = dir.join("a.html");
        assert!(!call(&mut views, "answer", json!({"question": "q"})).0);
        assert!(!call(&mut views, "answer", json!({"question": "q", "answer": "a", "box": "nobody"})).0);
        let (ok, text) = call(&mut views, "answer", json!({"question": "なぜ\u{1b}[31m？\n二行", "answer": "`a.rs:1` で動く。\u{1b}]0;x\u{7}次の文。\u{202e}", "line": "bc"}));
        assert!(ok && text.contains("Attached to line bc"), "{text}");
        // Without a place given, the place being viewed now
        press(&mut views[0], "→");
        assert!(call(&mut views, "answer", json!({"question": "ここは", "answer": "B です。"})).0);
        assert!(views[0].say.contains("会話からの答えが付いた：B"));
        let saved = serde_json::from_str(&std::fs::read_to_string(dir.join("a.talk.json")).unwrap()).unwrap();
        let back = talk::load(&views[0].d, &saved);
        let got: Vec<_> = back.iter().map(|t| (t.place, t.q.as_str(), t.a.as_str(), t.chat, t.done)).collect();
        assert_eq!(got, [(Place::Edge(1), "なぜ[31m？ 二行", "a.rs:1 で動く。]0;x次の文。", true, true), (Place::Node(1), "ここは", "B です。", true, true)]);
        assert_eq!(back[0].sentences(), ["a.rs:1 で動く。", "]0;x次の文。"], "t picks a sentence");
        assert!(talk::markdown(&views[0].d, &back).contains("**問** ここは（会話から）"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
