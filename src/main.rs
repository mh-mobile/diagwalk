//! Reads archify diagrams by moving through them in the terminal. Shows the same thing as the HTML, and can open the HTML in the current state.

mod artitail;
mod ask;
mod canvas;
mod chat;
mod code;
mod doctor;
mod finish;
mod graph;
mod link;
mod mcp;
mod page;
mod svg;
mod talk;
mod text;
mod ui;
mod view;

use ask::Agent;
use finish::Finish;
use ratatui::crossterm::event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::crossterm::{cursor, execute, style::Print, terminal};
use ratatui::layout::Position;
use std::io::{IsTerminal, Write, stdout};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};
use text::ja;
use view::View;

fn help() -> &'static str {
    tr!(
        "archify の図を、ターミナルで動かして読む。

  diagwalk 図.json [別の図.json ...] [--repo リポジトリ]   archify で HTML にして開く（HTML は JSON の隣に残る）
  diagwalk 図.html [別の図.html ...] [--repo リポジトリ]   archify の HTML を開く
  diagwalk フォルダー [...] [--repo リポジトリ]            中の図を、名前の順に開く
  diagwalk                                                 ~/.diagwalk で、いちばん新しい話題のフォルダーを開く（tab で次の図）
  diagwalk 図.json --print [桁数]                          文字で出す（動かさない）
  diagwalk mcp                                             エージェントの MCP サーバー（stdio）。開いている窓で見ている所を
                                                           エージェントが見て、指し、答えを図に残せる
  diagwalk doctor                                          要るものがそろっているかを見る（何も変えない）。足りなければ直す 1 行を出す

--session id  図を作った Claude Code か Codex の会話。質問はその会話のエージェントに聞く。
              ? のあと tab で深く聞くと、その会話を写して続け、--repo のコードを読んで答える。
              もう一度 tab（会）で、その会話そのものに送る（diagwalk mcp を登録した会話が開いている間）。
--repo と --session は、図かフォルダーと一緒に一度渡せば、次からは覚えている。

DIAGWALK_AGENT  会話が分からないときに聞くほう（claude か codex。既定は入っているほう、両方なら claude）
DIAGWALK_CLAUDE_MODEL  claude が答えるときのモデル（既定は sonnet）
DIAGWALK_CODEX_MODEL   codex が答えるときのモデル（既定は codex の既定）
DIAGWALK_MODEL         上の 2 つがないときに、どちらにも使うモデル
ARCHIFY         archify.mjs の場所（既定は ~/.claude/skills/archify か ~/.agents/skills/archify の bin/archify.mjs）",
        "Read archify diagrams in the terminal, and watch them move.

  diagwalk a.json [b.json ...] [--repo REPO]   make the HTML with archify and open it (the HTML stays next to the JSON)
  diagwalk a.html [b.html ...] [--repo REPO]   open archify HTML
  diagwalk FOLDER [...] [--repo REPO]          open the diagrams in it, in name order
  diagwalk                                     open the newest topic folder in ~/.diagwalk (tab for the next one)
  diagwalk a.json --print [COLUMNS]            print as text (no moving)
  diagwalk mcp                                 MCP server for the agent (stdio): it sees what you look at in the
                                               open window, points at places, and leaves answers on the diagram
  diagwalk doctor                              check what diagwalk needs (changes nothing); prints the line that fixes what is missing

--session ID  The Claude Code or Codex conversation that made the diagram. Questions go to that agent.
              Press tab after ? to ask deep: it forks that conversation and reads the code in --repo to answer.
              Press tab again (@) to send it to that conversation itself (while it is open, with diagwalk mcp).
--repo and --session are remembered once given with diagrams or a folder.

DIAGWALK_AGENT  who answers when there is no conversation (claude or codex; default: the one installed, claude if both)
DIAGWALK_CLAUDE_MODEL  the model claude answers with (default: sonnet)
DIAGWALK_CODEX_MODEL   the model codex answers with (default: codex's own default)
DIAGWALK_MODEL         used for both when the one above is unset
ARCHIFY         where archify.mjs is (default: bin/archify.mjs in ~/.claude/skills/archify or ~/.agents/skills/archify)"
    )
}

#[derive(Default, Debug, PartialEq)]
struct Args {
    files: Vec<PathBuf>,
    repo: Option<PathBuf>,
    session: Option<String>,
    print: Option<f64>,
    help: bool,
    /// What was given but isn't used, and why (said on opening)
    dropped: Vec<String>,
}

/// The arguments as the OS gives them: a path that isn't UTF-8 is still a path.
fn args(list: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut a = Args::default();
    let mut list = list.peekable();
    // A flag is never taken as the value of the one before it
    let not_flag = |s: &OsString| !s.to_string_lossy().starts_with('-');
    while let Some(s) = list.next() {
        match s.to_str() {
            Some("-h" | "--help") => a.help = true,
            Some("--repo") => a.repo = Some(list.next_if(not_flag).ok_or(tr!("--repo の後に、リポジトリの場所が要る", "--repo needs the repository's path after it"))?.into()),
            Some("--session") => match list.next_if(not_flag) {
                Some(id) if id.to_str().is_some_and(is_id) => a.session = id.into_string().ok(),
                // An unexpanded ${CLAUDE_SESSION_ID} and the like is dropped (it opens without one), and it says so
                given => a.dropped.push(match given {
                    Some(v) if ja() => format!("--session の {} は会話の id ではないので、使わない", v.to_string_lossy()),
                    Some(v) => format!("--session {} isn't a conversation id, so it isn't used", v.to_string_lossy()),
                    None => tr!("--session の後に会話の id がないので、使わない", "--session has no conversation id after it, so it isn't used").into(),
                }),
            },
            Some("--print") => {
                let cols = list.peek().and_then(|n| n.to_str()?.parse::<f64>().ok());
                if cols.is_some() {
                    list.next();
                }
                if cols.is_some_and(|c| !c.is_finite()) {
                    return Err(tr!("--print の桁数は数で", "--print takes a number of columns").into());
                }
                a.print = Some(cols.unwrap_or(100.0).clamp(20.0, 1000.0));
            }
            Some(s) if s.starts_with('-') => return Err(if ja() { format!("{s} は分からない") } else { format!("unknown option: {s}") }),
            _ => a.files.push(s.into()),
        }
    }
    Ok(a)
}

/// A conversation id (claude and codex both use the UUID shape: 8-4-4-4-12 hex digits joined by hyphens).
/// It also becomes a codex argument, so no other shape is taken.
fn is_id(s: &str) -> bool {
    s.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && s.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
}

/// Whether it's a diagram. Leaves out archify's records and locks passed along in *.json
/// (hidden ones like .archify-delivery-lock.json too) and earlier questions.
fn is_diagram(f: &Path) -> bool {
    let name = f.file_name().unwrap_or_default().to_string_lossy();
    !name.starts_with('.') && ![".delivery.json", ".delivery-pending.json", ".delivery-lock.json", ".receipt.json", ".talk.json"].iter().any(|s| name.ends_with(s))
}

/// The diagrams directly in the folder. In name order (diagrams whose order matters start with 1-, 2-).
fn diagrams(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json") && is_diagram(p)).collect();
    all.sort();
    all
}

/// The topic folder (directly in home) whose diagram JSON is newest. The folder's own time isn't used: writing questions or a summary changes it too.
fn newest(home: &Path) -> Option<PathBuf> {
    let time = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    std::fs::read_dir(home).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.is_dir()).filter_map(|d| Some((diagrams(&d).iter().filter_map(time).max()?, d))).max().map(|(_, d)| d)
}

/// The diagrams to open. Folders expand to the diagrams in them, in the order given. With nothing given, the topic folder with the newest diagram.
/// Then diagwalk chose the diagrams, so the given --repo and --session aren't remembered for them (only what was remembered before is read).
fn choose(a: &mut Args, home: &Path) -> Result<Vec<PathBuf>, String> {
    if a.files.is_empty() {
        if a.repo.is_some() || a.session.is_some() {
            a.dropped.push(tr!("図を渡していないので、--repo と --session は使わない（図かフォルダーと一緒に渡す）", "No diagram was given, so --repo and --session aren't used (give them with a diagram or a folder)").into());
        }
        (a.repo, a.session) = (None, None);
        return newest(home).map(|d| diagrams(&d)).ok_or_else(|| {
            if ja() {
                format!("{} に話題のフォルダーがない。エージェントで /diagwalk <理解したいこと> と打つと作られる。図かフォルダーを渡しても開ける（diagwalk --help）。", home.display())
            } else {
                format!("No topic folder in {}. Type /diagwalk <what you want to understand> to your agent to make one, or pass a diagram or a folder (diagwalk --help).", home.display())
            }
        });
    }
    if let Some(r) = a.repo.as_ref().filter(|r| !r.is_dir()) {
        return Err(if ja() { format!("--repo の {} はフォルダーではない", r.display()) } else { format!("--repo {} isn't a folder", r.display()) });
    }
    Ok(a.files.iter().flat_map(|f| if f.is_dir() { diagrams(f) } else { vec![f.clone()] }).filter(|f| is_diagram(f)).collect())
}

/// A memo beside a diagram is written only over nothing or over a memo: never over a file that holds
/// something else (a diagram passed as `x.repo`, say). like: what the memo holds.
fn ours(memo: &Path, like: fn(&str) -> bool) -> bool {
    match std::fs::read(memo) {
        Ok(b) => std::str::from_utf8(&b).is_ok_and(|s| s.trim().is_empty() || like(s.trim())),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// Remembers the id of the conversation that made the diagram, beside the diagram. If none is given, the one remembered before.
fn remember(file: &Path, session: Option<&str>) -> Option<String> {
    let memo = file.with_extension("session");
    if let Some(s) = session.filter(|_| ours(&memo, is_id)) {
        let _ = std::fs::write(&memo, s);
    }
    session.map(String::from).or_else(|| std::fs::read_to_string(&memo).ok().map(|s| s.trim().to_string()).filter(|s| is_id(s)))
}

/// A diagram as read from its file, and a doubt about archify's HTML (if any).
struct Read {
    d: svg::Diagram,
    page: PathBuf,
    doubt: Option<String>,
}

/// Reads the diagram in a file, nothing else (no memos, no questions): again while open too. A JSON is made into
/// its HTML first when that is older.
fn read(file: &Path, repo: Option<&Path>) -> Result<Read, String> {
    let mut data = None;
    let mut page = file.to_path_buf();
    if file.extension().is_some_and(|e| e == "json") {
        let json = std::fs::read_to_string(file).map_err(|e| e.to_string())?;
        let json: serde_json::Value = serde_json::from_str(&json).map_err(|e| if ja() { format!("JSON として読めない：{e}") } else { format!("not valid JSON: {e}") })?;
        page = file.with_extension("html");
        if !page::fresh(file, &page) {
            page = page::deliver(file, &json, repo)?;
        }
        data = Some(json);
    }
    let mut d = svg::read(&std::fs::read_to_string(&page).map_err(|e| e.to_string())?)?;
    if let Some(data) = &data {
        svg::add_views(&mut d, data);
    }
    let doubt = data.as_ref().and_then(|data| svg::doubt(&d, data)).map(|what| {
        let version = page::version().map(|v| format!(" {v}")).unwrap_or_default();
        if ja() { format!("archify{version} の HTML の形が変わったかもしれない（{what}）") } else { format!("archify{version} may have changed its HTML ({what})") }
    });
    Ok(Read { d, page, doubt })
}

fn load(file: &Path, repo: Option<&Path>, session: Option<&str>) -> Result<View, String> {
    // A repository given once is used from then on
    let memo = file.with_extension("repo");
    let known = std::fs::read_to_string(&memo).ok().map(|s| PathBuf::from(s.trim())).filter(|p| p.is_dir());
    let given = repo.and_then(|r| std::path::absolute(r).ok()).filter(|p| p.is_dir());
    let repo = repo.or(known.as_deref());
    let Read { d, page, doubt } = read(file, repo)?;
    // Remembered only for a diagram that opened
    if let Some(full) = given.filter(|_| ours(&memo, |s| s.starts_with('/') && !s.contains('\n'))) {
        let _ = std::fs::write(&memo, full.to_string_lossy().as_bytes());
    }
    let mut v = View::new(d, page, repo.map(Path::to_path_buf));
    // Ask the agent that has the conversation's record (it can be copied). Without a record, ask whichever is installed, without copying
    let session = remember(file, session);
    v.conversation = session.clone();
    v.relays = link::dir().join("relay");
    let agent = session.as_deref().and_then(Agent::of);
    v.session = session.filter(|_| agent.is_some());
    v.agent = agent.unwrap_or_else(Agent::guess);
    if let Some(w) = doubt {
        eprintln!("{}{}{w}", file.display(), tr!("：", ": "));
        v.say = w;
    }
    // What was asked before
    match finish::saved(&v.page.with_extension("talk.json")) {
        Ok(list) => {
            v.talk = talk::load(&v.d, &serde_json::Value::Array(list));
            let lost = v.talk.iter().filter(|t| t.lost.is_some()).count();
            if lost > 0 {
                tell(&mut v.say, if ja() { format!("前の問答 {lost} 件は、図から消えた箱や線のものなので、全体に付けた（元の場所も覚えている）") } else { format!("{lost} earlier questions were about boxes or lines no longer in the diagram; they are under the whole diagram (their place is kept)") });
            }
        }
        Err(why) => {
            eprintln!("{why}");
            tell(&mut v.say, why);
        }
    }
    Ok(v)
}

/// Adds a notice to what the screen says, keeping what is already there.
fn tell(say: &mut String, what: String) {
    *say = if say.is_empty() { what } else { format!("{say}  {what}") };
}

fn main() -> ExitCode {
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            let _ = writeln!(std::io::stderr(), "{why}");
            ExitCode::FAILURE
        }
    }
}

fn start() -> Result<(), String> {
    // MCP server: only JSON-RPC on stdout
    if std::env::args_os().nth(1).is_some_and(|a| a == "mcp") {
        return mcp::serve().map_err(|e| e.to_string());
    }
    if std::env::args_os().nth(1).is_some_and(|a| a == "doctor") {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let (claude, codex) = ask::homes(&|k| std::env::var(k).ok());
        let (report, ok) = doctor::report(&home, (&claude, &codex), &exe, page::archify().map(|p| (p, page::version())), &doctor::version);
        print!("{report}");
        return if ok { Ok(()) } else { Err(tr!("足りないものがある（直す 1 行は上に）", "Something is missing (the line that fixes it is above)").into()) };
    }
    let mut a = args(std::env::args_os().skip(1)).map_err(|why| format!("{why}\n\n{}", help()))?;
    if a.help {
        println!("{}", help());
        return Ok(());
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".diagwalk");
    let files = choose(&mut a, &home)?;
    if files.is_empty() {
        return Err(format!("{}\n\n{}", tr!("開く図がない。", "No diagram to open."), help()));
    }
    let (mut views, mut watches) = (vec![], vec![]);
    let mut bad = vec![];
    for f in &files {
        match load(f, a.repo.as_deref(), a.session.as_deref()) {
            Ok(v) => {
                views.push(v);
                watches.push(Watch::new(f));
            }
            Err(why) => bad.push(if ja() { format!("{} を開けません：{why}", f.display()) } else { format!("can't open {}: {why}", f.display()) }),
        }
    }
    // Even if one fails, the others open
    if views.is_empty() {
        return Err(bad.join("\n"));
    }
    // What was said on opening is printed again after quitting (the screen hides what went to stderr)
    let mut notices: Vec<String> = views.iter().map(|v| v.say.clone()).filter(|s| !s.is_empty()).collect();
    if !bad.is_empty() {
        eprintln!("{}", bad.join("\n"));
        notices.extend(bad.iter().cloned());
        let n = bad.len();
        tell(&mut views[0].say, if ja() { format!("開けなかった図が {n} 枚ある（終わると理由が出る）") } else { format!("{n} diagrams couldn't be opened (why is shown when you quit)") });
    }
    for d in &a.dropped {
        eprintln!("{d}");
        notices.push(d.clone());
        tell(&mut views[0].say, d.clone());
    }
    if let Some(cols) = a.print {
        for v in &mut views {
            if let Some(repo) = &v.repo {
                v.cited = code::cited(repo, &v.d.cited());
            }
        }
        return print(&views, cols, &mut stdout().lock(), !bad.is_empty());
    }
    if !(std::io::stdin().is_terminal() && stdout().is_terminal()) {
        return Err(tr!("端末で開いてください（--print なら文字で出せます）", "Open it in a terminal (--print prints it as text)").into());
    }
    for v in &mut views {
        v.check_sources();
    }
    // A terminal crossterm can't wait on (stdin opened from /dev/tty, on macOS) would leave a blank screen at full CPU
    if event::poll(Duration::ZERO).is_err() {
        return Err(tr!("この端末からは読めません。端末でそのまま開いてください（--print なら文字で出せます）", "Can't read this terminal; open it in a terminal as it is (--print prints it as text)").into());
    }
    let asked_before: Vec<usize> = views.iter().map(|v| v.talk.len()).collect();
    // Where the agent (diagwalk mcp) makes requests. The socket is removed on exit (on a crash too)
    let link = match link::open(&link::dir(), link::hello(&views)) {
        Ok(l) => Some(l),
        Err(e) => {
            views[0].say = if ja() { format!("エージェントとつなぐ口を開けない：{e}") } else { format!("can't open the socket for the agent: {e}") };
            None
        }
    };
    let done = run(&mut views, &mut watches, link.as_ref().map(|l| &l.rx));
    LOOP.store(false, Ordering::Relaxed);
    // Everything is saved before the terminal is put back: after a hangup, nothing about the terminal may come first
    // Try every save; say at the end what couldn't be done
    let mut failed: Vec<String> = vec![];
    for v in &mut views {
        // Stop the agents still answering; what was still waiting is kept as failed, with how far it got
        for t in &mut v.talk {
            t.stop();
        }
        match save(v, true) {
            Ok(None) => {}
            Ok(Some(notice)) => notices.push(notice),
            Err(e) => failed.push(e),
        }
    }
    let draft = done.unwrap_or_else(|e| {
        // After a hangup the screen is gone anyway: not a failure
        if !STOP.load(Ordering::Relaxed) && !hung_up(0, 0) {
            failed.push(if ja() { format!("画面を出せません：{e}") } else { format!("can't draw the screen: {e}") });
        }
        None
    });
    let (draft, tells) = draft.map_or((None, false), |(d, t)| (Some(d), t));
    // If the diagrams were only opened and looked at, the earlier summary stays as it is
    let added = views.iter().zip(&asked_before).any(|(v, &n)| v.talk.len() > n);
    let new = added || views.iter().any(|v| v.talk.iter().any(|t| t.gone));
    let mut wrote = None;
    if new || draft.is_some() {
        match finish::notes(&views, draft.as_deref(), added) {
            Ok(Some((path, said))) => {
                notices.extend(said);
                wrote = Some(path);
            }
            Ok(None) => {}
            Err(e) => failed.push(if ja() { format!("まとめを書けません：{e}") } else { format!("can't write the notes: {e}") }),
        }
    }
    restore();
    // The terminal may be gone (closed pane, SIGHUP): never panic on printing
    let mut err = std::io::stderr();
    for n in &notices {
        let _ = writeln!(err, "{n}");
    }
    if let Some(path) = wrote {
        let what = if draft.is_some() { tr!("まとめを書きました", "Wrote the summary") } else { tr!("聞いたことを書きました", "Wrote what you asked") };
        let _ = writeln!(stdout(), "{what}{}{}", tr!("：", ": "), path.display());
        // Only when the summary screen said so
        if tells
            && let Some(said) = tell_done(&views, &path)
        {
            let _ = writeln!(stdout(), "{said}");
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
}

/// The open relay of the conversation a window belongs to, and that conversation.
fn relay(views: &[View]) -> Option<(PathBuf, String)> {
    views.iter().find_map(|v| {
        let session = v.conversation.clone()?;
        Some((chat::find(&v.relays, &session)?, session))
    })
}

/// After Q, tells the conversation beside where the summary is, when its relay is open (Claude Code: while it runs;
/// Codex: once its agent has called a diagwalk tool). What to say about it, or None when there is no relay.
fn tell_done(views: &[View], notes: &Path) -> Option<String> {
    let (sock, session) = relay(views)?;
    // The conversation doesn't know this window's folder
    let notes = std::path::absolute(notes).unwrap_or_else(|_| notes.to_path_buf());
    let sent = chat::send(sock, session, view::finished(ja(), &chat::id(), &notes)).recv();
    Some(match sent {
        Ok(chat::Sent::Yes) => tr!("会話に、まとめの場所を知らせた", "Told the conversation where the summary is").into(),
        Ok(chat::Sent::No(why) | chat::Sent::Maybe(why)) => {
            if ja() { format!("会話に知らせられなかったかもしれない（{why}）。会話で「終わった」と伝えてください") } else { format!("The conversation may not have been told ({why}). Say you're done there") }
        }
        Err(_) => return None,
    })
}

/// --print: the diagrams as text. Err (so the exit status says so) when some couldn't be opened.
fn print(views: &[View], cols: f64, out: &mut impl Write, failed: bool) -> Result<(), String> {
    for v in views {
        let text = canvas::Canvas::new(&v.d, canvas::square(v.d.area[2] / cols)).text().join("\n");
        if writeln!(out, "== {}\n{text}", v.d.title).is_err() {
            break; // the reader closed first
        }
        // For the agent checking what it made: the boxes that cite no code
        let none: Vec<&str> = v.d.unsourced().into_iter().map(|n| v.d.nodes[n].label.as_str()).collect();
        if !none.is_empty() && writeln!(out, "{}{}", tr!("根拠のない箱：", "Boxes with no sources: "), none.join(tr!("、", ", "))).is_err() {
            break;
        }
        // And what each cited line says: one pointing at a blank line or a `}` is fixed while making it
        let mut cited = vec![];
        for (n, node) in v.d.nodes.iter().enumerate() {
            for (k, s) in v.d.sources.get(&n).into_iter().flatten().enumerate() {
                if let Some(line) = v.cited.get(&(n, k)) {
                    cited.push(format!("  {}  {}:{}  {}", node.label, s.path, s.line, text::trim(code::said(line), 80)));
                }
            }
        }
        if !cited.is_empty() && writeln!(out, "{}\n{}", tr!("根拠の行：", "Cited lines:"), cited.join("\n")).is_err() {
            break;
        }
    }
    if failed { Err(tr!("開けなかった図がある（理由は上に）", "Some diagrams couldn't be opened (why is above)").into()) } else { Ok(()) }
}

/// Whether the terminal draws box-drawing characters full-width.
fn plain() -> bool {
    let _ = execute!(stdout(), cursor::MoveTo(0, 0), Print('─'));
    cursor::position().is_ok_and(|p| p.0 > 1)
}

/// Saves a view's questions. A talk file that can't be read is moved aside on the first try (Ok(Some) says so),
/// and the second try writes a new one. Any other failure is an error.
fn save(v: &View, last: bool) -> Result<Option<String>, String> {
    let fail = |e: std::io::Error| if ja() { format!("問答を残せません：{e}") } else { format!("can't save the questions: {e}") };
    match finish::keep(v, last) {
        Ok(()) => Ok(None),
        // Moved aside: it is no longer there
        Err(first) if first.kind() != std::io::ErrorKind::WouldBlock && !v.page.with_extension("talk.json").exists() => finish::keep(v, last).map(|()| Some(first.to_string())).map_err(fail),
        Err(e) => Err(fail(e)),
    }
}

/// Takes in what came (answers, sends), and saves the questions of a view that changed,
/// so a closed pane or a crash loses nothing that was already answered.
fn catch_up(views: &mut [View]) {
    for v in views.iter_mut() {
        v.listen();
        if std::mem::take(&mut v.dirty) {
            match save(v, false) {
                Ok(None) => {}
                Ok(Some(say)) | Err(say) => v.say = say,
            }
        }
    }
}

/// Set when the pane is closed (SIGHUP) or diagwalk is told to stop (SIGTERM): it then quits like q.
static STOP: AtomicBool = AtomicBool::new(false);
/// When the first SIGTERM came (ms on the monotonic clock, 0: none yet). A second one 2 s or more later ends diagwalk
/// at once (say it is waiting for the editor); one sent right after it (kill twice from a script) still lets it save.
static TERM: AtomicU64 = AtomicU64::new(0);

extern "C" fn stop(sig: i32) {
    STOP.store(true, Ordering::Relaxed);
    // Never on a second SIGHUP: a closed pane may send two, and the questions must still be saved
    if sig != 15 {
        return;
    }
    let now = ms() + 1;
    if TERM.compare_exchange(0, now, Ordering::Relaxed, Ordering::Relaxed).is_err_and(|first| now >= first + 2000) {
        // SAFETY: signal and raise may be called in a signal handler. None is SIG_DFL: SIGTERM's own action ends the process
        unsafe {
            signal(15, None);
            raise(15);
        }
    }
}

#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: std::ffi::c_long,
}

unsafe extern "C" {
    fn signal(sig: i32, handler: Option<extern "C" fn(i32)>) -> usize;
    fn raise(sig: i32) -> i32;
    fn clock_gettime(clock: i32, t: *mut Timespec) -> i32;
}

/// The monotonic clock in ms. clock_gettime may be called in a signal handler (Instant isn't said to be safe there).
fn ms() -> u64 {
    // CLOCK_MONOTONIC
    const CLOCK: i32 = if cfg!(target_os = "linux") { 1 } else { 6 };
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: fills in one timespec
    unsafe { clock_gettime(CLOCK, &mut t) };
    t.sec as u64 * 1000 + t.nsec as u64 / 1_000_000
}

/// Quit like q on SIGHUP and SIGTERM (1 and 15 on macOS and Linux): save the questions, put the terminal back.
fn catch_stop() {
    // SAFETY: the handler only touches atomics and calls what is allowed in a signal handler
    unsafe {
        signal(1, Some(stop));
        signal(15, Some(stop));
    }
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(target_os = "linux")]
type Nfds = std::ffi::c_ulong;
#[cfg(not(target_os = "linux"))]
type Nfds = std::ffi::c_uint;

unsafe extern "C" {
    fn poll(fds: *mut PollFd, n: Nfds, timeout: i32) -> i32;
}

/// Waits up to `ms` for input on the terminal `fd`; true when it hung up (the pane was closed).
/// crossterm can't be left to wait itself: on a hung-up terminal its read gets 0 bytes (or EIO) forever and never returns.
fn hung_up(fd: i32, ms: i32) -> bool {
    // POLLIN 1. POLLERR 8, POLLHUP 0x10, POLLNVAL 0x20 (the same on macOS and Linux)
    let mut p = PollFd { fd, events: 1, revents: 0 };
    // SAFETY: one valid pollfd. A signal (EINTR, -1) is no hangup: the caller looks at STOP
    unsafe { poll(&mut p, 1, ms) > 0 && p.revents & 0x38 != 0 }
}

/// Whether the screen loop has the terminal: not while the editor has it, nor once the loop has ended (the saves run then).
static LOOP: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn _exit(code: i32) -> !;
}

/// Ends diagwalk when the terminal `fd` stays hung up for `wait` (10 s) while the screen loop has it. crossterm can be caught
/// reading a closed pane for good (half an escape sequence, a cursor query not answered yet), at full CPU, never back
/// to look at STOP or hung_up. What was answered is saved already (catch_up saves each change), unless another window held the folder then.
/// 10 s: longer than the loop's own slow steps after a hangup (a save waiting 1 s for the folder lock, git grep in
/// a big repository for a question's prompt), so it doesn't cut short what would end by itself.
/// ponytail: agents still answering are left running (their groups aren't kept in one place); keep them in a list to kill them here
fn watch(fd: i32, wait: Duration) {
    std::thread::spawn(move || {
        let mut since = None;
        loop {
            std::thread::sleep(Duration::from_millis(200));
            // Not hung_up(fd, long): unread input wakes poll at once
            if !LOOP.load(Ordering::Relaxed) || !hung_up(fd, 0) {
                since = None;
            } else if since.get_or_insert_with(Instant::now).elapsed() >= wait {
                // SAFETY: ends the process without running anything more (the main thread may be stuck anywhere)
                unsafe { _exit(1) };
            }
        }
    });
}

/// The terminal is left as it was put back (the screen is ended by `start`, after saving).
fn run(views: &mut [View], watches: &mut [Watch], asks: Option<&Receiver<link::Ask>>) -> std::io::Result<Option<(String, bool)>> {
    // Not ratatui::init: its panic hook reports a failed restore with eprintln!, which panics again (abort) once the pane is closed
    catch_panic();
    catch_stop();
    LOOP.store(true, Ordering::Relaxed);
    watch(0, Duration::from_secs(10));
    enter()?;
    // Never dropped: dropping says with eprintln! when it can't show the cursor, which panics once the pane is closed.
    // restore() shows the cursor
    let mut term = std::mem::ManuallyDrop::new(ratatui::Terminal::new(ratatui::backend::CrosstermBackend::new(stdout()))?);
    let plain = plain();
    term.clear()?;
    show(&mut term, views, watches, plain, asks)
}

/// Raw mode, the alternate screen, and taking the mouse and pastes.
fn enter() -> std::io::Result<()> {
    terminal::enable_raw_mode()?;
    execute!(stdout(), terminal::EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste)
}

/// Puts the terminal back as far as it can. Nothing is said when it can't: the terminal may be gone (closed pane).
/// A panic in any thread (the one making a prompt, say) puts the terminal back and, while the screen loop has it,
/// quits like q, saving: else the screen would go on drawing over a terminal put back. Not while the editor has the
/// terminal: the summary being written there comes back first. The message shows after it.
fn catch_panic() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if LOOP.load(Ordering::Relaxed) {
            STOP.store(true, Ordering::Relaxed);
        }
        restore();
        hook(info);
    }));
}

fn restore() {
    let _ = execute!(stdout(), DisableMouseCapture, DisableBracketedPaste, terminal::LeaveAlternateScreen, cursor::Show);
    let _ = terminal::disable_raw_mode();
}

/// Edits the draft in an editor. Meanwhile, the screen belongs to the editor.
fn edit(term: &mut ratatui::DefaultTerminal, draft: &str) -> std::io::Result<Option<String>> {
    let path = draft_file(draft)?;
    let editor = ["VISUAL", "EDITOR"].into_iter().find_map(|k| std::env::var(k).ok().filter(|s| !s.trim().is_empty())).unwrap_or("vi".into());
    restore();
    LOOP.store(false, Ordering::Relaxed);
    // Passed to the shell so settings like "code --wait" work too. The path goes as an argument, not interpreted
    let done = std::process::Command::new("sh").args(["-c", &format!("{editor} \"$1\""), "diagwalk"]).arg(&path).status();
    LOOP.store(true, Ordering::Relaxed);
    // Before the screen is taken back: that fails once the pane is closed, and the file would be left behind
    let text = read_draft(&path);
    let _ = std::fs::remove_file(&path);
    enter()?;
    term.clear()?;
    Ok(text.filter(|_| done.is_ok_and(|s| s.success())))
}

/// The draft in a new file for the editor: a name no one can guess, made new (not through a link put there first), that only we can read.
fn draft_file(draft: &str) -> std::io::Result<PathBuf> {
    use std::hash::{BuildHasher, RandomState};
    use std::os::unix::fs::OpenOptionsExt;
    let path = std::env::temp_dir().join(format!("diagwalk-draft-{:016x}.md", RandomState::new().hash_one(std::time::SystemTime::now())));
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path)?.write_all(draft.as_bytes())?;
    Ok(path)
}

/// What the editor left. Bytes that aren't UTF-8 are replaced, not refused; None (keep the draft) when it can't be read.
fn read_draft(path: &Path) -> Option<String> {
    std::fs::read(path).ok().map(|b| text::clean(&String::from_utf8_lossy(&b)))
}

/// When done, the checked summary (if any).
fn show(term: &mut ratatui::DefaultTerminal, views: &mut [View], watches: &mut [Watch], plain: bool, asks: Option<&Receiver<link::Ask>>) -> std::io::Result<Option<(String, bool)>> {
    let (mut at, mut last, mut looked) = (0, Instant::now(), Instant::now());
    let mut finish: Option<Finish> = None;
    let mut parked: Option<Finish> = None;
    loop {
        if STOP.load(Ordering::Relaxed) {
            return Ok(None);
        }
        // A diagram read again may have another title
        let titles: Vec<String> = views.iter().map(|v| v.d.title.clone()).collect();
        execute!(stdout(), terminal::BeginSynchronizedUpdate)?;
        term.draw(|f| {
            ui::draw(&mut ui::Pen { buf: f.buffer_mut(), plain }, &titles, at, &mut views[at], finish.as_mut());
            // Only while typing, put the real cursor where text goes (the IME's candidates and text being converted show there)
            if let Some(p) = views[at].seen.caret {
                f.set_cursor_position(p);
            }
        })?;
        execute!(stdout(), terminal::EndSynchronizedUpdate)?;
        // 30 times a second while moving. When still, almost nothing happens until a key is pressed
        let busy = match &finish {
            Some(f) => !f.done,
            None => views[at].moving() || views.iter().any(|v| v.waiting() > 0),
        };
        // diagwalk waits for input itself and asks crossterm only for what is already there (see hung_up).
        // A hangup in the microseconds between the two still sends crossterm into its loop: watch ends it then
        if hung_up(0, if busy { 33 } else { 400 }) {
            return Ok(None);
        }
        while !STOP.load(Ordering::Relaxed) && !hung_up(0, 0) && event::poll(Duration::ZERO)? {
            match (event::read()?, &mut finish) {
                (Event::Key(k), _) if k.kind == KeyEventKind::Release => {}
                (Event::Key(k), Some(f)) => match k.code {
                    KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(None),
                    // A draft that couldn't be made doesn't replace the summary checked before
                    KeyCode::Enter if f.can_finish() => return Ok(Some((f.draft.clone(), f.tells))),
                    KeyCode::Char('e') if f.done => {
                        let draft = f.draft.clone();
                        // Edited only when changed (a failed draft taken as it is still isn't a summary)
                        if let Some(text) = edit(term, &draft)?.filter(|t| *t != draft) {
                            (f.draft, f.edited) = (text, true);
                        }
                    }
                    KeyCode::Char('q') => return Ok(None),
                    // The draft waits (with what was edited) until Q again
                    KeyCode::Esc => parked = finish.take(),
                    KeyCode::Down | KeyCode::Char('j') => f.scroll += 1,
                    KeyCode::Up | KeyCode::Char('k') => f.scroll = f.scroll.saturating_sub(1),
                    KeyCode::PageDown | KeyCode::Char(' ') => f.scroll += 10,
                    KeyCode::PageUp => f.scroll = f.scroll.saturating_sub(10),
                    _ => {}
                },
                (Event::Mouse(m), Some(f)) => match m.kind {
                    MouseEventKind::ScrollUp => f.scroll = f.scroll.saturating_sub(3),
                    MouseEventKind::ScrollDown => f.scroll += 3,
                    _ => {}
                },
                (Event::Key(k), None) if k.code == KeyCode::Char('Q') && views[at].typing.is_none() && views[at].code.is_none() => finish = summary(views, at, &mut parked),
                (Event::Key(k), None) if matches!(k.code, KeyCode::Tab | KeyCode::BackTab) && views.len() > 1 && views[at].typing.is_none() && views[at].code.is_none() => {
                    at = switch(views, at, k.code == KeyCode::BackTab);
                }
                (Event::Key(k), None)
                    if !views[at].key(k) => {
                        return Ok(None);
                    }
                (Event::Paste(s), None) => views[at].paste(&s),
                (Event::Mouse(m), None) => mouse(&mut views[at], m.kind, Position { x: m.column, y: m.row }),
                _ => {}
            }
        }
        // The agent's requests. Even when still, they wait at most 400 ms
        for ask in asks.into_iter().flat_map(Receiver::try_iter).filter(|a| !a.late()) {
            let _ = ask.reply.send(link::answer(views, at, finish.is_some(), &ask.req));
        }
        let now = Instant::now();
        // At most 0.5 s: the waiting dots go on at their pace on a still screen (it wakes every 400 ms), and a stall
        // (an editor open) doesn't make things jump
        let dt = (now - last).as_secs_f64().min(0.5);
        last = now;
        catch_up(views);
        pass(&mut views[at], finish.as_mut(), dt);
        // The files are looked at once a second. Not under the summary: it's about the diagram as it was
        if finish.is_none() && looked.elapsed() >= Duration::from_secs(1) {
            looked = Instant::now();
            for (v, w) in views.iter_mut().zip(watches.iter_mut()) {
                w.look(v);
            }
        }
    }
}

/// A diagram read again, and when its HTML was modified after reading.
type Reread = (Result<Read, String>, Option<SystemTime>);

/// A diagram's file, watched while open (an agent fixing the diagram writes it again).
struct Watch {
    file: PathBuf,
    /// When the file and its HTML were modified, as of the last reading
    stamp: [Option<SystemTime>; 2],
    /// Being read again, with when the HTML was modified after reading
    reading: Option<Receiver<Reread>>,
}

impl Watch {
    fn new(file: &Path) -> Watch {
        Watch { file: file.to_path_buf(), stamp: stamp(file), reading: None }
    }

    /// Reads the diagram again once its file changed and then stayed still for a second (it may still be being
    /// written), on another thread (archify may take seconds). What was read is put in between questions: not while
    /// one is being typed. Failing, the diagram stays as it was until the file changes again.
    fn look(&mut self, v: &mut View) {
        if let Some(rx) = &self.reading {
            if v.typing.is_some() {
                return;
            }
            match rx.try_recv() {
                Ok((read, html)) => {
                    self.stamp[1] = html;
                    match read {
                        Ok(r) => v.redrawn(r.d, r.page, r.doubt),
                        Err(why) => v.say = if ja() { format!("図を読み直せなかった（前の図のまま）：{why}") } else { format!("Couldn't read the diagram again (it stays as it was): {why}") },
                    }
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {}
            }
            self.reading = None;
            return;
        }
        let now = stamp(&self.file);
        let still = now.iter().flatten().all(|t| t.elapsed().is_ok_and(|d| d >= Duration::from_secs(1)));
        if now != self.stamp && still {
            let (tx, rx) = channel();
            let (file, repo) = (self.file.clone(), v.repo.clone());
            // The HTML made from the JSON now is newer, and isn't a change. The JSON's time is the one before reading:
            // written again meanwhile, it is read again
            std::thread::spawn(move || {
                let _ = tx.send((read(&file, repo.as_deref()), stamp(&file)[1]));
            });
            (self.stamp, self.reading) = (now, Some(rx));
        }
    }
}

/// When a diagram's file and its HTML were last modified.
fn stamp(file: &Path) -> [Option<SystemTime>; 2] {
    [file.to_path_buf(), file.with_extension("html")].map(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok())
}

/// Q: the summary (a parked one, else a new draft) once something was answered and nothing is awaited; else the view says why not.
/// An x or esc pressed before means nothing after it (they count only as the very next key).
fn summary(views: &mut [View], at: usize, parked: &mut Option<Finish>) -> Option<Finish> {
    views[at].forget_x();
    if views.iter().any(|v| v.waiting() > 0) {
        views[at].say = tr!("答えを待っている。来てから Q でまとめる", "Waiting for answers. Press Q again once they're in").into();
    } else if views.iter().any(|v| v.talk.iter().any(finish::answered)) {
        let mut f = finish::resume(views, parked.take()).unwrap_or_else(|earlier| Finish::start(views, earlier.as_deref()));
        // What enter will do is shown before it is pressed
        f.tells = relay(views).is_some();
        return Some(f);
    } else {
        views[at].say = tr!("まだ何も聞いていない。q で終わる", "Nothing asked yet. q quits").into();
    }
    None
}

/// tab (back: shift-tab): the next diagram, at the same box where it has it. Returns where it went.
fn switch(views: &mut [View], at: usize, back: bool) -> usize {
    // The diagram left forgets an x or esc pressed in it; come_from does the same for the one entered
    views[at].forget_x();
    let (id, mode) = (views[at].d.nodes[views[at].at].id.clone(), views[at].mode.clone());
    let to = (at + if back { views.len() - 1 } else { 1 }) % views.len();
    views[to].come_from(&id, &mode);
    to
}

/// Time passes for what is on the screen: the summary being drafted, else the diagram
/// (under the summary, a sequence keeps its step).
fn pass(v: &mut View, finish: Option<&mut Finish>, dt: f64) {
    match finish {
        Some(f) => {
            f.listen();
            f.clock += dt;
        }
        None => v.tick(dt),
    }
}

/// Shifts the viewed area (in cells).
fn pan(v: &mut View, dx: f64, dy: f64) {
    if let Some(cam) = &mut v.cam {
        (cam.0, cam.1) = (cam.0 + dx, cam.1 + dy);
        (v.aim, v.free) = (*cam, true);
    }
}

fn mouse(v: &mut View, kind: MouseEventKind, p: Position) {
    let wheel = |up: bool| if up { -3i32 } else { 3 };
    // Using the mouse comes between x and the next key (only moving it doesn't)
    if kind != MouseEventKind::Moved {
        v.forget_x();
    }
    match kind {
        // Only over the diagram (a sideways swipe over the right panel or code doesn't move it)
        MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight if v.code.is_none() && v.seen.map.contains(p) => pan(v, if kind == MouseEventKind::ScrollLeft { -6.0 } else { 6.0 }, 0.0),
        MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
            let by = wheel(kind == MouseEventKind::ScrollUp);
            if v.seen.panel.contains(p) {
                v.scroll_panel(by as isize);
            } else if let Some(c) = &mut v.code {
                let most = c.lines.as_ref().map_or(0, |l| l.len().saturating_sub(1));
                c.top = c.top.saturating_add_signed(by as isize).min(most);
            } else {
                // The wheel moves the diagram. Two-finger trackpad scrolling arrives as the wheel, so zooming with it jumped 6x at once
                pan(v, 0.0, by as f64);
            }
        }
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some((_, url)) = v.seen.link.clone().filter(|l| l.0.contains(p)) {
                if let Err(why) = artitail::open(&url) {
                    v.say = why;
                }
            } else if let Some((r, kx, ky)) = v.seen.mini.filter(|m| m.0.contains(p)) {
                let b = v.drawn().bounds;
                let (w, h) = (v.seen.map.width as f64, v.seen.map.height as f64);
                v.free = true;
                v.aim = (b.left as f64 + (p.x - r.x) as f64 * kx - w / 2.0, b.top as f64 + (p.y - r.y) as f64 * ky - h / 2.0);
            } else if let Some(&item) = v.seen.lines.get(&p.y).filter(|_| v.seen.panel.contains(p)) {
                v.focus = Some(item);
            } else if let Some(&owner) = v.seen.hits.get(&(p.x, p.y)) {
                v.select(owner);
            } else if v.seen.map.contains(p) {
                v.drag = Some((p.x, p.y));
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            if let Some((x, y)) = v.drag {
                pan(v, x as f64 - p.x as f64, y as f64 - p.y as f64);
                v.drag = Some((p.x, p.y));
            }
        }
        MouseEventKind::Up(_) => v.drag = None,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Result<Args, String> {
        args(s.split_whitespace().map(OsString::from))
    }

    #[test]
    fn arguments() {
        let a = parse("a.json b.html --repo /r --print 80").unwrap();
        assert_eq!((a.files.len(), a.repo, a.print), (2, Some("/r".into()), Some(80.0)));
        assert_eq!(parse("--print a.json").unwrap(), Args { files: vec!["a.json".into()], print: Some(100.0), ..Default::default() });
        for bad in ["--repo", "a.json --what"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(parse("").unwrap().files.is_empty());
        assert!(parse("--help").unwrap().help);
        // A path that isn't UTF-8 is a path, not a crash
        use std::os::unix::ffi::OsStringExt;
        let odd = OsString::from_vec(b"a\xff.json".to_vec());
        assert_eq!(args([odd.clone()].into_iter()).unwrap().files, [PathBuf::from(odd)]);
        // --session doesn't take the next flag as its id, and says it is dropped
        let a = parse("--session --repo /r a.json").unwrap();
        assert_eq!((a.repo, a.session, a.files.len()), (Some("/r".into()), None, 1));
        assert!(a.dropped[0].contains("会話の id がない"), "{:?}", a.dropped);
        assert!(parse("--session ${CLAUDE_SESSION_ID} a.json").unwrap().dropped[0].contains("${CLAUDE_SESSION_ID} は会話の id ではない"));
        // Columns are a number
        assert!(parse("--repo --print a.json").is_err(), "a flag isn't the repository");
        for bad in ["--print nan a.json", "--print inf a.json"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let id = "3001a980-f25f-4182-beda-e82d8010abd5";
        assert_eq!(parse(&format!("a.json --session {id}")).unwrap().session.as_deref(), Some(id));
        for bad in ["--session ${CLAUDE_SESSION_ID}", "--session", "--session ../../x"] {
            assert_eq!(parse(bad).unwrap().session, None, "{bad}");
        }
        // Even 36 characters of hex and hyphens aren't taken unless UUID-shaped (it becomes a codex argument)
        assert!(is_id("01a23ad6-8c5e-7281-a2ed-07b4244e5003") && is_id(id));
        for bad in ["-1a23ad6-8c5e-7281-a2ed-07b4244e5003", "------------------------------------", "01a23ad68-c5e-7281-a2ed-07b4244e5003", "01a23ad6-8c5e-7281-a2ed-07b4244e500g", "01a23ad6-8c5e-7281-a2ed-07b4244e5003-"] {
            assert!(!is_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_diagram_changed_while_open_is_read_again_between_questions() {
        use svg::tests::{boxed, page};
        let dir = std::env::temp_dir().join(format!("diagwalk-reread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("d.html");
        // ago: how long ago it was written (from a second on, it's still)
        let write = |body: &str, ago: u64| {
            std::fs::write(&html, page(900, 400, body)).unwrap();
            std::fs::File::options().write(true).open(&html).unwrap().set_modified(SystemTime::now() - Duration::from_secs(ago)).unwrap();
        };
        let settle = |w: &mut Watch, v: &mut View| {
            for _ in 0..500 {
                w.look(v);
                if w.reading.is_none() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("not read");
        };
        write(&[boxed("a", 40, 40, "A"), boxed("b", 400, 40, "B"), boxed("c", 620, 200, "C")].concat(), 5);
        let mut v = load(&html, None, None).unwrap();
        let mut w = Watch::new(&html);
        (v.at, v.mode) = (1, view::Mode::Near);
        v.talk.push(view::tests::said(talk::Place::Node(2), None, "問", "文。"));
        w.look(&mut v);
        assert!(w.reading.is_none(), "unchanged");
        // Changed: read once it's still
        write(&[boxed("a", 40, 40, "A"), boxed("b", 400, 40, "B")].concat(), 0);
        w.look(&mut v);
        assert!(w.reading.is_none(), "still being written");
        write(&[boxed("a", 40, 40, "A"), boxed("b", 400, 40, "B")].concat(), 4);
        v.typing = Some(('?', "x".into()));
        w.look(&mut v);
        std::thread::sleep(Duration::from_millis(300));
        w.look(&mut v);
        assert!(w.reading.is_some() && v.d.nodes.len() == 3, "not put in while a question is typed");
        v.typing = None;
        settle(&mut w, &mut v);
        assert_eq!(v.d.nodes.len(), 2);
        assert!(v.at == 1 && v.mode == view::Mode::Near, "the box looked at is still looked at");
        assert!(v.talk[0].place == talk::Place::Whole && v.talk[0].lost.is_some(), "its question is under the whole diagram");
        assert!(v.say.contains("読み直した") && v.say.contains("1 件"), "{}", v.say);
        let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 140, 40));
        ui::draw(&mut ui::Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut v, None);
        // Not read: it stays as it was, and isn't tried again until it changes
        write("<p>no diagram</p>", 3);
        settle(&mut w, &mut v);
        assert!(v.say.contains("読み直せなかった") && v.d.nodes.len() == 2, "{}", v.say);
        v.say.clear();
        w.look(&mut v);
        assert!(w.reading.is_none() && v.say.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_sent_link_is_where_it_is_shown() {
        let mut v = view::tests::view();
        let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 140, 40));
        v.say = "ArtiTail に送りました（v1、クリックで開く）：https://artitail.example.ts.net/#0123456789ab".into();
        ui::draw(&mut ui::Pen { buf: &mut buf, plain: true }, &["x".into()], 0, &mut v, None);
        let (r, url) = v.seen.link.clone().expect("a link");
        assert_eq!(url, "https://artitail.example.ts.net/#0123456789ab");
        let shown: String = (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| (x, y))).map(|(x, y)| buf[(x, y)].symbol().to_string()).collect();
        assert!(shown.contains("ArtiTail") && shown.contains("0123456789ab"), "{shown}");
        v.say = "読み直した".into();
        ui::draw(&mut ui::Pen { buf: &mut buf, plain: true }, &["x".into()], 0, &mut v, None);
        assert!(v.seen.link.is_none());
    }

    #[test]
    fn the_mouse_moves_the_diagram_and_the_panel() {
        let mut v = view::tests::view();
        let mut buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 140, 40));
        ui::draw(&mut ui::Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut v, None);
        let cam = v.cam.unwrap();
        let empty = (1..39).flat_map(|y| (0..90).map(move |x| (x, y))).find(|p| !v.seen.hits.contains_key(p)).unwrap();
        mouse(&mut v, MouseEventKind::Down(MouseButton::Left), empty.into());
        mouse(&mut v, MouseEventKind::Drag(MouseButton::Left), (empty.0 + 5, empty.1 + 2).into());
        assert_eq!((v.cam.unwrap(), v.free), ((cam.0 - 5.0, cam.1 - 2.0), true));
        mouse(&mut v, MouseEventKind::Up(MouseButton::Left), empty.into());
        mouse(&mut v, MouseEventKind::ScrollUp, (5, 5).into());
        mouse(&mut v, MouseEventKind::ScrollRight, (5, 5).into());
        assert_eq!((v.cam.unwrap(), v.zoom), ((cam.0 + 1.0, cam.1 - 5.0), 1.0), "the wheel only moves");
        mouse(&mut v, MouseEventKind::ScrollRight, (139, 5).into());
        assert_eq!(v.cam.unwrap(), (cam.0 + 1.0, cam.1 - 5.0), "the diagram doesn't move over the right panel");
        mouse(&mut v, MouseEventKind::ScrollDown, (139, 5).into());
        assert_eq!(v.scroll, 3);
        v.talk.push(view::tests::said(talk::Place::Whole, None, "問", "文。"));
        ui::draw(&mut ui::Pen { buf: &mut buf, plain: false }, &["x".into()], 0, &mut v, None);
        let y = *v.seen.lines.iter().find(|l| *l.1 == (0, 1)).unwrap().0;
        mouse(&mut v, MouseEventKind::Down(MouseButton::Left), (120, y).into());
        assert_eq!(v.focus, Some((0, 1)));
    }

    #[test]
    fn which_diagrams_open() {
        let home = std::env::temp_dir().join(format!("diagwalk-shelf-{}", std::process::id()));
        let names = |files: Vec<PathBuf>| -> Vec<String> { files.iter().map(|p| p.strip_prefix(&home).unwrap().display().to_string()).collect() };
        let none = |a: &mut Args| choose(a, &home).unwrap_err();
        assert!(none(&mut Args::default()).contains("/diagwalk"), "with no topic folder, it says how to make one");
        // Written in reverse name order (time order differs from name order). A non-diagram and a deeper diagram are written later into the older topic
        for f in [
            "run/relay/1.sock",
            "b-old/m.json",
            "b-old/z.json",
            "b-old/a.json",
            "a-new/2-b.json",
            "a-new/3-c.json",
            "a-new/1-a.json",
            "a-new/1-a.html",
            "a-new/1-a.notes.md",
            "b-old/a.delivery.json",
            "b-old/a.delivery-pending.json",
            "b-old/a.delivery-lock.json",
            "b-old/a.receipt.json",
            "b-old/a.talk.json",
            "b-old/.archify-delivery-lock.json",
            "b-old/.x.json",
            "b-old/.dot/d.json",
            "b-old/deep/c.json",
            "top.json",
            "run/2.sock",
        ] {
            std::fs::create_dir_all(home.join(f).parent().unwrap()).unwrap();
            std::fs::write(home.join(f), "{}").unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        let mut a = Args { repo: Some("/r".into()), session: Some("3001a980-f25f-4182-beda-e82d8010abd5".into()), ..Default::default() };
        assert_eq!(names(choose(&mut a, &home).unwrap()), ["a-new/1-a.json", "a-new/2-b.json", "a-new/3-c.json"], "the topic whose own diagram JSON (directly inside) is newest");
        assert_eq!((a.repo, a.session), (None, None), "chosen diagrams don't remember the given --repo and --session");
        assert!(a.dropped[0].contains("--repo と --session は使わない"), "and says so");
        let given = ["b-old", "x.json", "x.talk.json", "a-new/", "b-old/a.delivery.json", "b-old/.dot"].map(|f| home.join(f)).to_vec();
        let opened = names(choose(&mut Args { files: given.clone(), repo: Some(home.clone()), ..Default::default() }, &home).unwrap());
        let not_a_folder = choose(&mut Args { files: given, repo: Some(home.join("top.json")), ..Default::default() }, &home).unwrap_err();
        assert!(not_a_folder.contains("フォルダーではない"), "{not_a_folder}");
        assert_eq!(opened, ["b-old/a.json", "b-old/m.json", "b-old/z.json", "x.json", "a-new/1-a.json", "a-new/2-b.json", "a-new/3-c.json", "b-old/.dot/d.json"]);
        for gone in ["a-new", "b-old"] {
            std::fs::remove_dir_all(home.join(gone)).unwrap();
        }
        assert!(none(&mut Args::default()).contains("/diagwalk"), "a diagram directly in home and run/ aren't topics");
        std::fs::remove_dir_all(&home).unwrap();
        assert!(none(&mut Args::default()).contains("/diagwalk"));
    }

    #[test]
    fn a_memo_is_written_only_for_a_diagram_that_opened_and_never_over_another_file() {
        let dir = std::env::temp_dir().join(format!("diagwalk-memo-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("r")).unwrap();
        let id = "3001a980-f25f-4182-beda-e82d8010abd5";
        // A diagram that can't be read
        std::fs::write(dir.join("bad.html"), "not a diagram").unwrap();
        assert!(load(&dir.join("bad.html"), Some(&dir.join("r")), Some(id)).is_err());
        assert!(!dir.join("bad.repo").exists());
        // A diagram whose name is the memo's
        let html = svg::tests::page(900, 400, &svg::tests::boxed("a", 1, 1, "A"));
        for f in ["x.repo", "x.session"] {
            std::fs::write(dir.join(f), &html).unwrap();
            load(&dir.join(f), Some(&dir.join("r")), Some(id)).unwrap();
            assert_eq!(std::fs::read_to_string(dir.join(f)).unwrap(), html, "{f}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn printing_says_with_its_exit_status_that_a_diagram_failed() {
        let mut out = vec![];
        assert!(print(&[view::tests::view()], 80.0, &mut out, false).is_ok());
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("待ち受け") && !s.contains("根拠のない箱"), "{s}");
        assert!(print(&[view::tests::view()], 80.0, &mut vec![], true).is_err());
        // In a diagram about code, the boxes that cite none are named for the agent to check
        let mut v = view::tests::view();
        v.d.rev = Some("r".into());
        v.d.sources.insert(1, vec![svg::Source { path: "a.rs".into(), line: 1, label: "x".into() }]);
        let mut out = vec![];
        print(&[v], 80.0, &mut out, false).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.ends_with("根拠のない箱：待ち受け、とても長い名前の、箱に入らない箱\n"), "{s}");
        // What the cited lines say, once read
        let mut v = view::tests::view();
        v.d.sources.insert(1, vec![svg::Source { path: "a.rs".into(), line: 1, label: "x".into() }, svg::Source { path: "a.rs".into(), line: 7, label: "y".into() }]);
        v.cited.insert((1, 0), Some("}".into()));
        v.cited.insert((1, 1), None);
        let mut out = vec![];
        print(&[v], 80.0, &mut out, false).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.ends_with("根拠の行：\n  B  a.rs:1  }\n  B  a.rs:7  （その行はない）\n"), "{s}");
        // What a pull request changed is marked in the text too
        let mut v = view::tests::view();
        (v.d.nodes[0].change, v.d.edges[0].change) = (Some(svg::Change::Removed), Some(svg::Change::Added));
        let mut out = vec![];
        print(&[v], 80.0, &mut out, false).unwrap();
        let s = String::from_utf8(out).unwrap();
        assert!(s.contains("┌[−]─") && s.contains("+ 頼む"), "{s}");
    }

    #[test]
    fn finishing_tells_the_open_conversation_where_the_summary_is_and_nothing_else() {
        use std::io::{BufRead, BufReader};
        let dir = link::tests::tmp("done");
        let notes = dir.join("a.notes.md");
        let mut v = view::tests::view();
        (v.relays, v.conversation) = (dir.join("relay"), Some("s1".into()));
        // No relay (Codex before its agent called diagwalk, or no conversation): nothing is sent or said
        assert_eq!(tell_done(std::slice::from_ref(&v), &notes), None);
        let inbox = std::os::unix::net::UnixListener::bind(dir.join("inbox.sock")).unwrap();
        let got = std::thread::spawn(move || BufReader::new(inbox.accept().unwrap().0).lines().map_while(Result::ok).collect::<Vec<_>>());
        let relay = chat::relay(&dir, "s1".into(), chat::To::Inbox(dir.join("inbox.sock"), None)).unwrap();
        // Another conversation's window doesn't tell this one
        let mut other = view::tests::view();
        (other.relays, other.conversation) = (dir.join("relay"), Some("s2".into()));
        // A path given from here is made whole: the conversation doesn't know this window's folder
        assert_eq!(tell_done(&[other, v], Path::new("t/a.notes.md")).as_deref(), Some("会話に、まとめの場所を知らせた"));
        let sent = got.join().unwrap().join("\n");
        assert!(sent.contains("[diagwalk]") && sent.contains("Q を押して読み終え") && sent.contains(&std::env::current_dir().unwrap().join("t/a.notes.md").display().to_string()) && sent.contains(r#""session_id":"s1""#), "{sent}");
        drop(relay);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn picked_diagrams_are_not_remembered() {
        let home = std::env::temp_dir().join(format!("diagwalk-picked-{}", std::process::id()));
        std::fs::create_dir_all(home.join("t/r")).unwrap();
        let json = home.join("t/a.json");
        std::fs::write(&json, "{}").unwrap();
        std::thread::sleep(Duration::from_millis(15));
        let proof = r#"<script id="archify-source-evidence-data" type="application/json">{}</script>"#;
        std::fs::write(json.with_extension("html"), proof.to_string() + &svg::tests::page(900, 400, &svg::tests::boxed("a", 1, 1, "A"))).unwrap();
        let id = "3001a980-f25f-4182-beda-e82d8010abd5";
        let open = |files: Vec<PathBuf>| {
            let mut a = Args { files, repo: Some(home.join("t/r")), session: Some(id.into()), ..Default::default() };
            for f in choose(&mut a, &home).unwrap() {
                load(&f, a.repo.as_deref(), a.session.as_deref()).unwrap();
            }
        };
        open(vec![]);
        assert!(!json.with_extension("repo").exists() && !json.with_extension("session").exists(), "nothing is written for a diagram opened without arguments");
        open(vec![home.join("t")]);
        assert!(json.with_extension("repo").exists() && json.with_extension("session").exists(), "remembered when a folder is given");
        let v = load(&choose(&mut Args::default(), &home).unwrap()[0], None, None).unwrap();
        assert_eq!((v.repo, v.conversation.as_deref()), (Some(home.join("t/r")), Some(id)), "what was remembered is read even without arguments");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn an_answer_is_saved_when_it_comes_and_a_deletion_when_it_is_made() {
        use crate::ask::{Piece, given};
        let dir = std::env::temp_dir().join(format!("diagwalk-soon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut views = [view::tests::view()];
        views[0].page = dir.join("a.html");
        let mut t = talk::Talk::new(talk::Place::Node(0), None, None, "問".into());
        t.asking = Some(given(vec![Piece::Text("答え。".into())]));
        views[0].talk.push(t);
        catch_up(&mut views);
        assert!(!dir.join("a.talk.json").exists(), "not while it is still coming");
        views[0].talk[0].asking = Some(given(vec![Piece::Done]));
        catch_up(&mut views);
        assert!(std::fs::read_to_string(dir.join("a.talk.json")).unwrap().contains("答え。"));
        view::tests::press(&mut views[0], "]txx");
        assert!(views[0].talk[0].gone);
        catch_up(&mut views);
        assert!(!dir.join("a.talk.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_x_before_q_or_the_mouse_doesnt_count_after_it() {
        use view::tests::press;
        let asked = || {
            let mut v = view::tests::view();
            v.talk.push(view::tests::said(talk::Place::Node(0), None, "問", "文。"));
            v
        };
        let gone = |v: &View| v.talk[0].gone;
        // Q (refused here: another diagram still awaits an answer)
        let mut waiting = view::tests::view();
        waiting.talk.push(talk::Talk { asking: Some(ask::never()), ..talk::Talk::new(talk::Place::Whole, None, None, "待つ".into()) });
        let mut views = [asked(), waiting];
        press(&mut views[0], "]tx");
        assert!(summary(&mut views, 0, &mut None).is_none());
        press(&mut views[0], "x");
        assert!(!gone(&views[0]), "Q came between");
        // (tab: coming back to a diagram goes through come_from, which forgets it too)
        // The wheel, but not just moving the mouse
        let mut v = asked();
        press(&mut v, "]tx");
        mouse(&mut v, MouseEventKind::ScrollDown, (5, 5).into());
        press(&mut v, "x");
        assert!(!gone(&v), "the wheel came between");
        mouse(&mut v, MouseEventKind::Moved, (5, 5).into());
        press(&mut v, "x");
        assert!(gone(&v));
    }

    #[test]
    fn a_sequence_under_the_summary_keeps_its_step() {
        let mut v = view::tests::serial(3);
        let mut f = Finish::ready("x");
        pass(&mut v, Some(&mut f), 5.0);
        assert_eq!((v.clock, f.clock), (0.0, 5.0));
        pass(&mut v, None, 0.5);
        assert_eq!(v.clock, 0.5);
    }

    #[test]
    fn a_draft_the_editor_left_in_another_encoding_is_still_read() {
        let file = std::env::temp_dir().join(format!("diagwalk-draft-test-{}.md", std::process::id()));
        std::fs::write(&file, b"- \x82\xa0 sjis\n\x1b[31m").unwrap();
        assert_eq!(read_draft(&file).as_deref(), Some("- \u{fffd}\u{fffd} sjis\n[31m"));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read_draft(&file), None, "can't read it: keep the draft");
    }

    #[test]
    fn sighup_and_sigterm_ask_to_quit_instead_of_killing() {
        unsafe extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        catch_stop();
        for sig in [1, 15] {
            STOP.store(false, Ordering::Relaxed);
            // SAFETY: signals this test process, whose handler only sets STOP
            assert_eq!(unsafe { kill(std::process::id() as i32, sig) }, 0);
            for _ in 0..100 {
                if STOP.load(Ordering::Relaxed) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(STOP.load(Ordering::Relaxed), "{sig}");
        }
        STOP.store(false, Ordering::Relaxed);
    }

    #[test]
    fn a_second_sigterm_2_s_later_ends_it_but_one_right_after_or_a_second_sighup_does_not() {
        use std::os::unix::process::ExitStatusExt;
        const NAME: &str = "tests::a_second_sigterm_2_s_later_ends_it_but_one_right_after_or_a_second_sighup_does_not";
        // Run in a child (this test again): signals to the test runner itself would end it
        if let Ok(how) = std::env::var("DIAGWALK_SIGNAL_TWICE") {
            unsafe extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            let (sig, gap) = how.split_once(' ').unwrap();
            catch_stop();
            for _ in 0..2 {
                // SAFETY: signals this child process
                unsafe { kill(std::process::id() as i32, sig.parse().unwrap()) };
                std::thread::sleep(Duration::from_millis(gap.parse().unwrap()));
            }
            std::process::exit(0);
        }
        let twice = |sig: i32, gap: u64| std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", NAME]).env("DIAGWALK_SIGNAL_TWICE", format!("{sig} {gap}")).output().unwrap().status;
        assert_eq!(twice(15, 2200).signal(), Some(15));
        assert!(twice(15, 50).success(), "two at once (kill twice from a script) still save");
        assert!(twice(1, 2200).success());
    }

    #[test]
    fn the_draft_goes_to_a_new_file_no_one_can_guess() {
        use std::os::unix::fs::PermissionsExt;
        let (a, b) = (draft_file("x").unwrap(), draft_file("y").unwrap());
        assert_ne!(a, b);
        assert!(!a.to_string_lossy().contains(&std::process::id().to_string()));
        assert_eq!((std::fs::read_to_string(&a).unwrap().as_str(), std::fs::metadata(&a).unwrap().permissions().mode() & 0o777), ("x", 0o600));
        for f in [a, b] {
            std::fs::remove_file(f).unwrap();
        }
    }

    /// Runs a test again in a child process, alone: there, no other test spawns a process that could inherit a pty's
    /// fd (its other end kept open would never hang up), and the test may end the process. None when in the child.
    fn alone(name: &str) -> Option<std::process::Output> {
        if std::env::var_os("DIAGWALK_ALONE").is_some() {
            return None;
        }
        Some(std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", name]).env("DIAGWALK_ALONE", "1").output().unwrap())
    }

    /// A new pty: (the terminal's end, the program's end).
    fn pty() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        use std::os::fd::FromRawFd;
        #[cfg_attr(target_os = "linux", link(name = "util"))]
        unsafe extern "C" {
            fn openpty(master: *mut i32, slave: *mut i32, name: *mut std::ffi::c_char, term: *const std::ffi::c_void, size: *const std::ffi::c_void) -> i32;
        }
        let (mut m, mut s) = (-1, -1);
        // SAFETY: openpty fills in two new fds, owned below
        assert_eq!(unsafe { openpty(&mut m, &mut s, std::ptr::null_mut(), std::ptr::null(), std::ptr::null()) }, 0);
        unsafe { (std::os::fd::OwnedFd::from_raw_fd(m), std::os::fd::OwnedFd::from_raw_fd(s)) }
    }

    #[test]
    fn a_panic_in_another_thread_quits_like_q_but_not_while_in_the_editor() {
        if let Some(out) = alone("tests::a_panic_in_another_thread_quits_like_q_but_not_while_in_the_editor") {
            assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            return;
        }
        catch_panic();
        // While the editor has the terminal, the summary being written isn't dropped
        assert!(std::thread::spawn(|| panic!("making a prompt")).join().is_err());
        assert!(!STOP.load(Ordering::Relaxed));
        LOOP.store(true, Ordering::Relaxed);
        assert!(std::thread::spawn(|| panic!("making a prompt")).join().is_err());
        assert!(STOP.load(Ordering::Relaxed));
    }

    #[test]
    fn a_closed_pane_is_seen_as_a_hangup() {
        use std::os::fd::AsRawFd;
        if let Some(out) = alone("tests::a_closed_pane_is_seen_as_a_hangup") {
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
            return;
        }
        let (master, slave) = pty();
        let s = slave.as_raw_fd();
        assert!(!hung_up(s, 0), "a live terminal with nothing typed");
        std::fs::File::from(master.try_clone().unwrap()).write_all(b"x\n").unwrap();
        assert!(!hung_up(s, 100), "a live terminal with something typed");
        drop(master);
        let t = Instant::now();
        assert!(hung_up(s, 3000) && t.elapsed() < Duration::from_secs(1), "the other end closed");
    }

    #[test]
    fn a_closed_pane_ends_it_when_the_loop_is_stuck_but_not_while_the_loop_has_let_go() {
        use std::os::fd::AsRawFd;
        let t = Instant::now();
        if let Some(out) = alone("tests::a_closed_pane_ends_it_when_the_loop_is_stuck_but_not_while_the_loop_has_let_go") {
            assert_eq!(out.status.code(), Some(1), "{}", String::from_utf8_lossy(&out.stdout));
            // 1.5 s let go (it must not end then), then 1 s and a little stuck
            assert!(t.elapsed() > Duration::from_millis(2500), "ended while the loop had let go: {:?}", t.elapsed());
            return;
        }
        let (master, slave) = pty();
        watch(slave.as_raw_fd(), Duration::from_secs(1));
        drop(master);
        // The editor has the terminal, or the saves run
        std::thread::sleep(Duration::from_millis(1500));
        LOOP.store(true, Ordering::Relaxed);
        let t = Instant::now();
        // Stuck: only watch ends it
        std::thread::sleep(Duration::from_secs(10));
        panic!("still running {:?} after the loop took the closed pane", t.elapsed());
    }

    #[test]
    fn a_broken_talk_file_is_moved_aside_on_opening_and_the_user_is_told() {
        let dir = std::env::temp_dir().join(format!("diagwalk-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.html");
        std::fs::write(&file, svg::tests::page(900, 400, &svg::tests::boxed("a", 1, 1, "A"))).unwrap();
        std::fs::write(dir.join("x.talk.json"), "[{\"q\": 1").unwrap();
        let v = load(&file, None, None).unwrap();
        assert!(v.talk.is_empty() && v.say.contains("x.talk.json.bak"), "{}", v.say);
        assert_eq!(std::fs::read_to_string(dir.join("x.talk.json.bak")).unwrap(), "[{\"q\": 1");
        assert!(!dir.join("x.talk.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_repository_is_remembered() {
        let dir = std::env::temp_dir().join(format!("diagwalk-repo-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("r")).unwrap();
        let file = dir.join("x.html");
        std::fs::write(&file, svg::tests::page(900, 400, &svg::tests::boxed("a", 1, 1, "A"))).unwrap();
        assert_eq!(load(&file, None, None).unwrap().repo, None);
        load(&file, Some(&dir.join("r")), None).unwrap();
        assert_eq!(load(&file, None, None).unwrap().repo, Some(dir.join("r")));
        std::fs::remove_dir_all(dir.join("r")).unwrap();
        assert_eq!(load(&file, None, None).unwrap().repo, None, "a repository that's gone isn't used");
        let id = "3001a980-f25f-4182-beda-e82d8010abd5";
        assert_eq!(remember(&file, None), None);
        assert_eq!(remember(&file, Some(id)).as_deref(), Some(id));
        assert_eq!(remember(&file, None).as_deref(), Some(id));
        // A conversation without a record isn't copied, even if remembered
        assert_eq!(load(&file, None, Some(id)).unwrap().session, None);
        std::fs::write(file.with_extension("session"), "--x").unwrap();
        assert_eq!(remember(&file, None), None, "a broken memo isn't used");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
