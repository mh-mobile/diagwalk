//! エージェントとつなぐ口。`diagwalk mcp`（エージェントの MCP サーバー）が、開いている窓に頼む。
//! 窓は ~/.diagwalk/run/<pid>.sock で待ち、1 行の JSON に 1 行で返す。
//! 図の状態を読み書きするのは、画面を回している本体だけ。ここの糸は受け取って渡し、返事を待つ。
//! hello（窓を選ぶための、開いている図と会話の id）だけは、本体が手を離せなくても糸が答える。

use crate::finish;
use crate::graph::Way;
use crate::talk::{self, Place, Talk};
use crate::text::{clean, flat, ja};
use crate::tr;
use crate::view::{Mode, Target, View, deep};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// 本体へ渡す頼みと、返事を入れる口。
pub struct Ask {
    pub req: Value,
    pub reply: Sender<Value>,
    at: Instant,
}

/// 本体の返事を待つ長さ。
const WAIT: Duration = Duration::from_secs(3);

impl Ask {
    /// 糸がもう「手を離せない」と返した（返しかけている）頼み。遅れて効かせると、エージェントのやり直しと二重になる
    pub fn late(&self) -> bool {
        self.at.elapsed() > WAIT - Duration::from_millis(500)
    }
}

/// 待っている口。なくなるとき（終わる、落ちて巻き戻る）に、ソケットを消す。
pub struct Link {
    sock: PathBuf,
    pub rx: Receiver<Ask>,
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.sock);
    }
}

/// 窓が待つ場所。
pub fn dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".diagwalk/run")
}

/// run の中に <pid>.sock を作って待つ。run には本人しか入れない（0700）。
pub fn open(run: &Path, hello: Value) -> std::io::Result<Link> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(run)?;
    std::fs::set_permissions(run, std::fs::Permissions::from_mode(0o700))?;
    listen(run.join(format!("{}.sock", std::process::id())), hello)
}

pub fn listen(sock: PathBuf, hello: Value) -> std::io::Result<Link> {
    let _ = std::fs::remove_file(&sock); // 同じ pid で前に落ちた窓のもの
    let listener = UnixListener::bind(&sock)?;
    let (tx, rx) = channel();
    // ponytail: つなぎは 1 本ずつ順に。どの頼みもすぐ終わる
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let _ = serve(s, &hello, &tx);
        }
    });
    Ok(Link { sock, rx })
}

fn serve(s: UnixStream, hello: &Value, tx: &Sender<Ask>) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut out = s.try_clone()?;
    for line in BufReader::new(s.take(1 << 20)).lines() {
        let req: Value = serde_json::from_str(&line?).unwrap_or_default();
        let reply = if req["tool"] == "hello" {
            hello.clone()
        } else {
            let (back, answer) = channel();
            match tx.send(Ask { req, reply: back, at: Instant::now() }) {
                // 本体がエディタを開いている間（Q のあとの e）は、返せない
                Ok(()) => answer.recv_timeout(WAIT).unwrap_or_else(|_| no(tr!("diagwalk が手を離せない（エディタを開いているなど）。少しして、もう一度", "diagwalk is busy (an editor may be open). Try again shortly"))),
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

/// 窓を選ぶための、開いている図と、それを開いた会話。
pub fn hello(views: &[View]) -> Value {
    let list: Vec<Value> = views.iter().map(|v| json!({"title": v.d.title, "file": v.page.display().to_string(), "session": v.conversation, "repo": v.repo.as_ref().map(|r| r.display().to_string())})).collect();
    json!({"pid": std::process::id(), "diagrams": list})
}

/// 本体で答える。at は見ている図、summing は Q のまとめを開いているか。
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
        "answer" => keep(&mut views[at], args),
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

/// box か line の id。どちらもなければ、いま見ている所。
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

/// 会話の答えを、場所に付けて残す。? で聞いた問答と同じ形で、会話から来た印を付ける。
fn keep(v: &mut View, args: &Value) -> Value {
    let (q, a) = (flat(args["question"].as_str().unwrap_or("")), clean(args["answer"].as_str().unwrap_or("")).replace('`', "").trim().to_string());
    if q.is_empty() || a.is_empty() {
        return no("Both question and answer are needed.");
    }
    let place = match place(v, args) {
        Ok(p) => p,
        Err(why) => return no(why),
    };
    v.talk.push(Talk { a, done: true, chat: true, ..Talk::new(place, None, None, q) });
    v.latest = Some(v.talk.len() - 1);
    let name = talk::name(&v.d, place);
    v.say = if ja() { format!("会話からの答えが付いた：{name}") } else { format!("An answer from the conversation was added: {name}") };
    // 落ちても消えないよう、すぐ残す
    let saved = match finish::keep(v) {
        Ok(()) => String::new(),
        Err(e) => format!(" It couldn't be saved yet ({e}); diagwalk tries again when it closes."),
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

/// いま画面に出ているもの。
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
    out += &format!("selected: {}\n", selected(v));
    if let Place::Node(n) = v.place() {
        let b = &v.d.nodes[n];
        for (what, s) in [("sublabel", &b.sub), ("kind", &b.kind)].into_iter().filter(|s| !s.1.is_empty()) {
            out += &format!("  {what}: {s}\n");
        }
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
            let rev = v.d.rev.as_deref().unwrap_or("");
            let count = v.d.sources.get(&v.at).map_or(0, Vec::len);
            out += &format!("code open: {}:{} (source {}/{count} of {}: {}) at revision {}\n", s.path, s.line, c.source + 1, node(v, v.at), s.label, &rev[..rev.len().min(12)]);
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
        Some((c, s)) => out += &format!("typing: a {}question about the selected place: \"{s}\"\n", if *c == deep() { "deep " } else { "" }),
        None => {}
    }
    if let Some((n, s)) = v.focus {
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
            out += &format!("{pad}Q{tag}: {}\n{pad}A: {}\n", t.q, if t.done { t.a.replace('\n', " ") } else { "(waiting for the answer)".into() });
        }
    }
    let others: Vec<Place> = talk::places(&v.talk).into_iter().filter(|&p| p != here).collect();
    if !others.is_empty() {
        let n: usize = others.iter().map(|&p| talk::count(&v.talk, p).0).sum();
        out += &format!("Q&A elsewhere: {n} at {} other places\n", others.len());
    }
    out
}

/// 図の全部：箱、線、見どころ、根拠。id は show と answer に使える。
fn diagram(v: &View) -> String {
    let mut out = format!("diagram: \"{}\" ({})\n", v.d.title, v.page.display());
    if let Some(rev) = &v.d.rev {
        out += &format!("code: revision {rev}{}\n", v.repo.as_ref().map_or(String::new(), |r| format!(" of {}", r.display())));
    }
    out += "boxes (id \"label\" sublabel [kind]), with the code each cites (source n):\n";
    for (n, b) in v.d.nodes.iter().enumerate() {
        let sub = if b.sub.is_empty() { String::new() } else { format!(" {}", b.sub) };
        let kind = if b.kind.is_empty() { String::new() } else { format!(" [{}]", b.kind) };
        out += &format!("  {} \"{}\"{sub}{kind}\n", b.id, b.label);
        for (k, s) in v.d.sources.get(&n).into_iter().flatten().enumerate() {
            out += &format!("    source {}: {}:{} {}\n", k + 1, s.path, s.line, s.label);
        }
    }
    out += "lines (id: from → to \"label\"), in the order they happen:\n";
    for n in 0..v.d.edges.len() {
        out += &format!("  {}\n", edge(v, n).trim_start_matches("line "));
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

    /// テストごとの場所（ソケットの名前は 104 バイトまでなので、短く）。
    pub fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dw-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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
        assert_eq!(std::fs::metadata(&run).unwrap().permissions().mode() & 0o777, 0o700, "本人だけが入れる");
        let sock = run.join(format!("{}.sock", std::process::id()));
        assert!(sock.exists());
        // エージェントの側（MCP）は別の糸で。窓の側は、この糸で頼みを受けて答える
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
                crate::mcp::run(input.as_bytes(), &mut out, &run, &[]).unwrap();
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
        // diagram が出す id で、そのまま指せる
        assert!(text(0).contains("  b \"B\" [backend]\n") && text(0).contains("  bc: b → c \"書く\"\n"), "{}", text(0));
        assert_eq!(views[0].place(), Place::Edge(1));
        assert!(text(2).contains("selected: line bc: b → c \"書く\"") && text(2).contains("pointed: you pointed here (note: ここで書く)"), "{}", text(2));
        drop(link);
        assert!(!sock.exists(), "終わったら、ソケットは残さない");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_the_window_was_too_busy_for_is_not_done_later() {
        let dir = tmp("late");
        let link = listen(dir.join("1.sock"), json!({})).unwrap();
        let s = UnixStream::connect(dir.join("1.sock")).unwrap();
        writeln!(&s, "{}", json!({"tool": "answer", "args": {"question": "q", "answer": "a"}})).unwrap();
        let mut line = String::new();
        BufReader::new(&s).read_line(&mut line).unwrap();
        assert!(line.contains("手を離せない"), "{line}");
        // 本体が戻ってきても、もう効かせない（エージェントがやり直すと二重になる）
        assert!(link.rx.try_recv().unwrap().late());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn look_says_what_is_on_the_screen() {
        let mut v = view();
        v.d.sources.insert(1, vec![crate::svg::Source { path: "src/b.rs".into(), line: 3, label: "根拠".into() }]);
        v.d.rev = Some("0123456789abcdef".into());
        v.talk.push(crate::view::tests::said(Place::Node(1), None, "前の問", "前の答。次の文。"));
        v.talk.push(crate::view::tests::said(Place::Node(2), None, "よその問", "よその答"));
        press(&mut v, "→u");
        v.code = Some(crate::view::CodeView { source: 0, lines: Ok((1..=40).map(|i| format!("line{i}")).collect()), line: 3, top: 1, g: false });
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
        // 打っている間は動かさない。Q のまとめの間も
        let (ok, why) = call(&mut views, "show", json!({"box": "a"}));
        assert!(!ok && why.contains("質問を打っている") && views[0].at == 1, "{why}");
        press(&mut views[0], "\x1b\x1b");
        let r = answer(&mut views, 0, true, &json!({"tool": "show", "args": {"box": "a"}}));
        assert!(r["ok"] == false && r["text"].as_str().unwrap().contains("Q のまとめ"));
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

    #[test]
    fn an_answer_from_the_conversation_is_kept_with_the_diagram() {
        let dir = tmp("answer");
        let mut views = [view()];
        views[0].page = dir.join("a.html");
        assert!(!call(&mut views, "answer", json!({"question": "q"})).0);
        assert!(!call(&mut views, "answer", json!({"question": "q", "answer": "a", "box": "nobody"})).0);
        let (ok, text) = call(&mut views, "answer", json!({"question": "なぜ\u{1b}[31m？\n二行", "answer": "`a.rs:1` で動く。\u{1b}]0;x\u{7}次の文。\u{202e}", "line": "bc"}));
        assert!(ok && text.contains("Attached to line bc"), "{text}");
        // 場所を言わなければ、いま見ている所
        press(&mut views[0], "→");
        assert!(call(&mut views, "answer", json!({"question": "ここは", "answer": "B です。"})).0);
        assert!(views[0].say.contains("会話からの答えが付いた：B"));
        let saved = serde_json::from_str(&std::fs::read_to_string(dir.join("a.talk.json")).unwrap()).unwrap();
        let back = talk::load(&views[0].d, &saved);
        let got: Vec<_> = back.iter().map(|t| (t.place, t.q.as_str(), t.a.as_str(), t.chat, t.done)).collect();
        assert_eq!(got, [(Place::Edge(1), "なぜ[31m？ 二行", "a.rs:1 で動く。]0;x次の文。", true, true), (Place::Node(1), "ここは", "B です。", true, true)]);
        assert_eq!(back[0].sentences(), ["a.rs:1 で動く。", "]0;x次の文。"], "t で文を選べる");
        assert!(talk::markdown(&views[0].d, &back).contains("**問** ここは（会話から）"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
