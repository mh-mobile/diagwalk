//! Questions and answers. Tied to the part of the diagram asked about, and branching from sentences in an answer.

use crate::ask::{Asking, Piece};
use crate::svg::Diagram;
use crate::text::{clean, flat, ja};
use crate::tr;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

/// How many answers are awaited at once.
pub const AT_ONCE: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Whole,
    Node(usize),
    Edge(usize),
}

pub struct Talk {
    pub place: Place,
    /// Which question's answer, and which sentence of it, this was asked from
    pub parent: Option<(usize, usize)>,
    /// Where the code was, if asked with the code open
    pub code: Option<String>,
    pub q: String,
    pub a: String,
    pub done: bool,
    pub asking: Option<Asking>,
    /// Answered by reading code (asked deep)
    pub deep: bool,
    /// What is being read now, when asked deep
    pub reading: String,
    /// A deleted question. Kept so the numbers don't shift
    pub gone: bool,
    /// Added by the conversation's agent (MCP answer), not asked with ?
    pub chat: bool,
    /// The id of the text sent to the conversation beside. Waiting until the answer (MCP answer) comes
    pub sent: Option<String>,
    /// Stays the same across saves and windows; the talk file is merged by it
    pub id: String,
    /// This item as this window last read it from the talk file or wrote it there (None: not there). Changed here since,
    /// this window's wins when saving; unchanged, the file's (another window may have answered it since). Gone from the file since: deleted in another window
    pub seen: RefCell<Option<Value>>,
    /// Deleted here and taken out of the talk file from this place in it: brought back (esc), it goes back there
    pub back: Cell<Option<usize>>,
    /// No answer came (couldn't ask, couldn't send, stopped before it was done): `a` says why.
    /// Shown and kept, but never given to an agent as something answered
    pub failed: bool,
    /// The place it was saved with, when the diagram no longer has it (redrawn with other ids). Shown under
    /// the whole diagram meanwhile, and saved back as it was, so a later diagram that has it again finds it
    pub lost: Option<Value>,
}

impl Talk {
    pub fn new(place: Place, parent: Option<(usize, usize)>, code: Option<String>, q: String) -> Talk {
        Talk { place, parent, code, q, a: String::new(), done: false, asking: None, deep: false, reading: String::new(), gone: false, chat: false, sent: None, id: new_id(), seen: RefCell::new(None), back: Cell::new(None), failed: false, lost: None }
    }

    pub fn sentences(&self) -> Vec<String> {
        sentences(&self.a)
    }

    /// Takes what has arrived.
    pub fn listen(&mut self) {
        let Some(asking) = &self.asking else { return };
        while let Ok(p) = asking.rx.try_recv() {
            match p {
                Piece::Text(t) => self.a.push_str(&clean(&t).replace('`', "")),
                // An answer that arrives whole replaces the preface that arrived before
                Piece::Whole(t) => self.a = clean(&t).replace('`', ""),
                // A preface before using a tool isn't the answer
                Piece::Reading(r) => (self.a, self.reading) = (String::new(), clean(&r)),
                Piece::Done => {
                    // It may use bullet points even when told not to. Only drop the leading marks
                    self.a = self.a.lines().map(|l| l.strip_prefix("- ").or(l.strip_prefix("* ")).unwrap_or(l)).collect::<Vec<_>>().join("\n");
                    self.done = true;
                }
                Piece::Failed(why) => {
                    self.a = flat(&why);
                    (self.done, self.failed) = (true, true);
                }
            }
        }
        if self.done {
            self.asking = None;
        }
    }

    /// Why no answer came, when none did.
    fn cut(&self) -> &'static str {
        match (self.done, &self.sent) {
            (true, _) => "",
            (false, Some(_)) => tr!("（会話に送ったが、答えは来なかった）", " (sent to the conversation; no answer came)"),
            (false, None) => tr!("（答えの途中で終わった）", " (stopped before the answer was done)"),
        }
    }

    /// Quitting: one still waiting is kept as failed, saying how far it got.
    pub fn stop(&mut self) {
        self.listen();
        if !self.done {
            self.a = format!("{}{}", self.a, self.cut()).trim().to_string();
            (self.done, self.failed, self.asking) = (true, true, None);
        }
    }
}

/// Splits into sentences: after a full stop and the like (Japanese ones too), and at line breaks.
pub fn sentences(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut now = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1);
        if c != '\n' {
            now.push(c);
        }
        let end = match c {
            '\n' => true,
            // A closing bracket right after a Japanese full stop belongs to that sentence
            '。' | '！' | '？' => !next.is_some_and(|n| "」』）。！？".contains(*n)),
            '」' | '』' | '）' => i > 0 && "。！？".contains(chars[i - 1]),
            '.' | '!' | '?' => next == Some(&' '),
            _ => false,
        };
        if end {
            out.push(std::mem::take(&mut now));
        }
    }
    out.push(now);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// The questions at that place, in branching order. (index, depth)
pub fn thread(all: &[Talk], place: Place) -> Vec<(usize, usize)> {
    fn under(all: &[Talk], n: usize, depth: usize, out: &mut Vec<(usize, usize)>) {
        out.push((n, depth));
        for (i, t) in all.iter().enumerate() {
            if !t.gone && t.parent.is_some_and(|p| p.0 == n) {
                under(all, i, depth + 1, out);
            }
        }
    }
    let mut out = vec![];
    for (i, t) in all.iter().enumerate() {
        if !t.gone && t.place == place && t.parent.is_none() {
            under(all, i, 0, &mut out);
        }
    }
    out
}

/// The places that have questions, in the order asked.
pub fn places(all: &[Talk]) -> Vec<Place> {
    let mut out: Vec<Place> = vec![];
    for t in all.iter().filter(|t| !t.gone) {
        if !out.contains(&t.place) {
            out.push(t.place);
        }
    }
    out
}

pub fn count(all: &[Talk], place: Place) -> (usize, bool) {
    let here = all.iter().filter(|t| !t.gone && t.place == place);
    (here.clone().count(), here.clone().any(|t| !t.done))
}

/// Deletes that question and the ones that branched from it.
pub fn remove(all: &mut [Talk], n: usize) {
    all[n].gone = true;
    all[n].asking = None;
    for i in 0..all.len() {
        if !all[i].gone && all[i].parent.is_some_and(|p| p.0 == n) {
            remove(all, i);
        }
    }
}

/// Earlier questions sent along with a question. For a branch, the questions it came from in order; otherwise recent ones at the same place.
pub fn before(all: &[Talk], place: Place, parent: Option<(usize, usize)>) -> String {
    let mut list = vec![];
    if let Some((mut n, _)) = parent {
        list.push(n);
        while let Some((up, _)) = all[n].parent {
            list.push(up);
            n = up;
        }
        list.reverse();
    } else {
        list = (0..all.len()).filter(|&i| !all[i].gone && !all[i].failed && all[i].place == place).collect();
        list = list.split_off(list.len().saturating_sub(4));
    }
    let (q, a) = tr!(("問：", "答："), ("Q: ", "A: "));
    // What failed isn't an answer
    list.iter().filter(|&&i| !all[i].failed).map(|&i| format!("{q}{}\n{a}{}\n", all[i].q, all[i].a)).collect()
}

/// A line by what it joins and says (its key may change when the diagram is redrawn).
fn ends(d: &Diagram, n: usize) -> Value {
    let e = &d.edges[n];
    json!([d.nodes[e.from].label, d.nodes[e.to].label, e.label])
}

/// Where a question was asked, when the diagram no longer has that place.
pub fn was(t: &Talk) -> Option<String> {
    let at = t.lost.as_ref()?;
    Some(match &at["name"] {
        Value::String(s) => s.clone(),
        Value::Array(e) => format!("{} → {}", e.first()?.as_str()?, e.get(1)?.as_str()?),
        _ => at["node"].as_str().or(at["edge"].as_str())?.to_string(),
    })
}

/// The tags our prompts and the message to the conversation put material in.
pub const TAGS: &[&str] = &["title", "boxes", "links", "views", "looking_at", "highlighted", "code", "before", "about_this_sentence", "question", "diagram", "talk", "summary_before"];

/// Text from files (the diagram, code, earlier answers) going between tags in a prompt: a closing tag
/// in it (`</code>`, `</diagram>`…) can't end that part and pass the rest off as instructions, and one of
/// our tags opened in it (`<question>`, `<QUESTION>`) can't pass as ours. A `\` goes after such a `<`.
/// Cleaned first: the relay cleans the message again, and an invisible character dropped then
/// (`<` U+200B `/diagram>`) would join the tag back.
pub fn data(s: &str) -> String {
    let s = clean(s);
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.char_indices() {
        out.push(c);
        if c == '<' {
            // Characters that may not show (NBSP, U+3000, format characters clean() keeps) are skipped, and spaces
            // where it can't be code: `< /links>` and `< question>` are ours, `cmd < /dev/null` and `i < code.len()` aren't
            let typed = s[..i].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            fn skip(t: &str, spaces: bool) -> &str {
                t.trim_start_matches(|c: char| !c.is_ascii() || spaces && c.is_whitespace())
            }
            let after = &s[i + 1..];
            let close = after.starts_with('/') || skip(after, true).strip_prefix('/').is_some_and(|r| tag(skip(r, true), false).is_some());
            let open = tag(skip(after, false), typed).is_some() || tag(skip(after, true), typed).is_some_and(|r| r.trim_start().starts_with('>'));
            if close || open {
                out.push('\\');
            }
        }
    }
    out
}

/// What follows when s starts with one of our tag names as a whole word. Right after a word (`Vec<Code>`, a type)
/// only as we write them or in capitals; else in any case (`<Question>`).
fn tag(s: &str, typed: bool) -> Option<&str> {
    TAGS.iter().find_map(|t| {
        let (n, rest) = (s.get(..t.len())?, s.get(t.len()..)?);
        // In another case only as a whole tag (`<Question>`), not a component with attributes (`<Code lang="rs" />`)
        let whole = rest.trim_start_matches(|c: char| !c.is_ascii()).starts_with('>');
        let same = n == *t || n == t.to_uppercase() || !typed && whole && n.eq_ignore_ascii_case(t);
        (same && !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')).then_some(rest)
    })
}

pub fn name(d: &Diagram, place: Place) -> String {
    match place {
        Place::Whole => tr!("全体", "Whole diagram").into(),
        Place::Node(n) => d.nodes[n].label.clone(),
        Place::Edge(n) => {
            let e = &d.edges[n];
            let who = format!("{} → {}", d.nodes[e.from].label, d.nodes[e.to].label);
            if e.label.is_empty() { who } else { format!("{who}{}{}", tr!("：", ": "), e.label) }
        }
    }
}

/// The questions as Markdown. Branches are linked with quotes.
pub fn markdown(d: &Diagram, all: &[Talk]) -> String {
    written(d, all, true)
}

/// Only what was answered (for the summary): no failed questions.
pub fn answered(d: &Diagram, all: &[Talk]) -> String {
    written(d, all, false)
}

fn written(d: &Diagram, all: &[Talk], failed: bool) -> String {
    let mut out = String::new();
    let all_failed = |p: Place| all.iter().filter(|t| !t.gone && t.place == p).all(|t| t.failed);
    for place in places(all).into_iter().filter(|&p| failed || !all_failed(p)) {
        out += &format!("### {}\n\n", name(d, place));
        for (i, _) in thread(all, place).into_iter().filter(|&(i, _)| failed || !all[i].failed) {
            let t = &all[i];
            if let Some((p, s)) = t.parent
                && let Some(quote) = all[p].sentences().get(s) {
                    out += &format!("> {quote}\n\n");
                }
            let code = t.code.as_ref().map_or(String::new(), |c| if ja() { format!("（{c}）") } else { format!(" ({c})") }) + if t.deep { tr!("（コードを読んで答えた）", " (answered after reading the code)") } else { "" }
                + if t.chat { tr!("（会話から）", " (from the conversation)") } else { "" }
                + if t.failed { tr!("（答えは得られなかった）", " (no answer)") } else { "" }
                + &was(t).map_or(String::new(), |w| if ja() { format!("（元は「{w}」）") } else { format!(" (was on \"{w}\")") });
            out += &format!("**{}** {}{code}\n\n{}{}\n\n", tr!("問", "Q"), t.q, t.a, t.cut());
        }
    }
    out
}

/// An id no other item gets, in this window or another (time, pid and a counter).
fn new_id() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{:x}-{:x}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// The id of the n-th saved item. Files from before ids had none: the place in the file stands in,
/// the same in every window that reads that file.
fn saved_id(v: &Value, n: usize) -> String {
    v["id"].as_str().map_or_else(|| format!("old-{n}"), String::from)
}

/// The parent of the n-th saved item as (id, sentence). Files from before ids point by place in the list.
fn saved_parent(list: &[Value], n: usize) -> Option<(String, usize)> {
    let p = list[n]["parent"].as_array()?;
    let s = p.get(1)?.as_u64()? as usize;
    match p.first()? {
        Value::String(id) => Some((id.clone(), s)),
        k => k.as_u64().map(|k| k as usize).filter(|&k| k < n).map(|k| (saved_id(&list[k], k), s)),
    }
}

/// A place as saved. With the names, to find the place again when a redraw changed the ids.
fn spot(d: &Diagram, place: Place) -> Value {
    match place {
        Place::Whole => json!({}),
        Place::Node(n) => json!({"node": d.nodes[n].id, "name": d.nodes[n].label}),
        Place::Edge(n) => json!({"edge": d.edges[n].key, "name": ends(d, n)}),
    }
}

/// A saved place in the diagram: by id, else by name (a redraw may change the ids). None: no longer there.
fn find(d: &Diagram, at: &Value) -> Option<Place> {
    if let Some(id) = at["node"].as_str() {
        d.nodes.iter().position(|n| n.id == id).or_else(|| d.nodes.iter().position(|n| at["name"].as_str() == Some(n.label.as_str()))).map(Place::Node)
    } else if let Some(key) = at["edge"].as_str() {
        d.edges.iter().position(|e| e.key == key).or_else(|| (0..d.edges.len()).find(|&e| at["name"] == ends(d, e))).map(Place::Edge)
    } else {
        Some(Place::Whole)
    }
}

/// The questions moved onto the diagram read again while open, as if it had been closed and opened again
/// (see load): what is in flight (answers coming, a deletion esc can bring back) stays.
pub fn redrawn(old: &Diagram, new: &Diagram, all: &mut [Talk]) {
    for i in 0..all.len() {
        let at = all[i].lost.clone().unwrap_or_else(|| spot(old, all[i].place));
        let place = find(new, &at);
        all[i].lost = place.is_none().then_some(at);
        // One asked from an answer is where that answer is (asked after it, so already moved)
        all[i].place = all[i].parent.map_or(place.unwrap_or(Place::Whole), |p| all[p.0].place);
    }
}

/// For the next time it's opened. Places are remembered by name (the numbers change when the diagram is fixed).
pub fn save(d: &Diagram, all: &[Talk]) -> Value {
    let kept = |i: usize| !all[i].gone && all[i].done;
    let list: Vec<Value> = (0..all.len())
        .filter(|&i| kept(i))
        .map(|i| {
            let t = &all[i];
            let place = spot(d, t.place);
            let parent = t.parent.filter(|p| kept(p.0)).map(|(p, s)| json!([all[p].id, s]));
            let place = t.lost.clone().unwrap_or(place);
            json!({"id": t.id, "place": place, "parent": parent, "code": t.code, "deep": t.deep, "chat": t.chat, "failed": t.failed, "sent": t.sent, "q": t.q, "a": t.a})
        })
        .collect();
    Value::Array(list)
}

/// This window's items as saved, by id.
fn forms(d: &Diagram, all: &[Talk]) -> HashMap<String, Value> {
    save(d, all).as_array().into_iter().flatten().map(|v| (saved_id(v, 0), v.clone())).collect()
}

/// What to write to a talk file that now holds `disk` (another window may have written it since):
/// its items stay in their order, this window's deletions are taken out (with what grew from them),
/// what this window changed replaces theirs, one brought back (esc) goes back where it was and new ones go at the end.
/// An item this window read or wrote before but the file no longer has was deleted in another window, and isn't put back.
/// Nothing is marked as written: `wrote` does that once the file is written.
pub fn merge(d: &Diagram, all: &[Talk], disk: &[Value]) -> Vec<Value> {
    let mut mine = forms(d, all);
    let gone: HashSet<&str> = all.iter().filter(|t| t.gone).map(|t| t.id.as_str()).collect();
    let mut dropped: HashSet<String> = HashSet::new();
    let mut out = vec![];
    for n in 0..disk.len() {
        let (id, parent) = (saved_id(&disk[n], n), saved_parent(disk, n));
        if gone.contains(id.as_str()) || parent.as_ref().is_some_and(|p| dropped.contains(&p.0)) {
            dropped.insert(id);
            continue;
        }
        // Unchanged here since this window read or wrote it: the file's stays (another window may have answered it since)
        let changed = |m: &Value| all.iter().find(|t| t.id == id).is_none_or(|t| t.seen.borrow().as_ref() != Some(m));
        let mut v = mine.remove(&id).filter(changed).unwrap_or_else(|| disk[n].clone());
        // Write the old form in the new one: an id, and the parent by id
        v["id"] = json!(id);
        v["parent"] = parent.map_or(Value::Null, |(p, s)| json!([p, s]));
        out.push(v);
    }
    let mut back = vec![];
    let mut new = vec![];
    for t in all.iter().filter(|t| t.seen.borrow().is_none()) {
        let Some(v) = mine.remove(&t.id) else { continue };
        if !dropped.contains(v["parent"][0].as_str().unwrap_or("")) {
            match t.back.get() {
                Some(n) => back.push((n, v)),
                None => new.push(v),
            }
        }
    }
    back.sort_by_key(|b| b.0);
    for (n, v) in back {
        out.insert(n.min(out.len()), v);
    }
    out.extend(new);
    out
}

/// After `list` (merged from `disk`) was written: what this window now knows the file holds.
pub fn wrote(d: &Diagram, all: &[Talk], disk: &[Value], list: &[Value]) {
    let mut mine = forms(d, all);
    let written: HashSet<String> = list.iter().enumerate().map(|(n, v)| saved_id(v, n)).collect();
    for t in all {
        if written.contains(&t.id) {
            // Where the file's version was kept, this window's is unchanged since `seen`: it stays the baseline
            if let Some(v) = mine.remove(&t.id) {
                t.seen.replace(Some(v));
            }
            t.back.set(None);
        } else if t.gone {
            // Deleted here: no longer in the file. If it had been there, remember where
            if let Some(n) = (0..disk.len()).find(|&n| saved_id(&disk[n], n) == t.id) {
                t.back.set(Some(n));
            }
            t.seen.replace(None);
        }
        // Else not answered yet, or deleted in another window (still seen, so it isn't put back)
    }
}

pub fn load(d: &Diagram, saved: &Value) -> Vec<Talk> {
    let list = saved.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let text = |v: &Value| v.as_str().map(clean);
    let mut out: Vec<Talk> = vec![];
    for (n, v) in list.iter().enumerate() {
        let at = &v["place"];
        let place = find(d, at);
        // Questions at a place gone from the diagram go to the whole diagram (the original place is remembered)
        let lost = place.is_none().then(|| at.clone());
        let parent = saved_parent(list, n).and_then(|(id, s)| Some((out.iter().position(|t| t.id == id)?, s)));
        let place = parent.map_or(place.unwrap_or(Place::Whole), |p| out[p.0].place);
        // sent: the id the question went to the conversation with, so its answer still finds it (even after failing)
        let t = Talk { a: text(&v["a"]).unwrap_or_default(), done: true, deep: v["deep"] == true, chat: v["chat"] == true, failed: v["failed"] == true, sent: text(&v["sent"]), lost, id: saved_id(v, n), ..Talk::new(place, parent, text(&v["code"]), text(&v["q"]).unwrap_or_default()) };
        out.push(t);
    }
    // What was read, as this window would save it: unchanged, the file's version is kept (see merge)
    for (t, v) in out.iter().zip(save(d, &out).as_array().into_iter().flatten()) {
        t.seen.replace(Some(v.clone()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::tests::three;

    #[test]
    fn code_and_comparisons_pass_through_but_tags_split_by_hidden_characters_dont() {
        for code in ["Vec<Talk>", "Option<Code>", "Box<Diagram>", "while i < code.len() {", "a <b", "cmd < /dev/null", "x < 上限 / 2", "a<é/b", "return <Code lang=\"rs\" />", "<Links />"] {
            assert_eq!(data(code), code);
        }
        for hidden in ["\u{61c}", "\u{34f}", "\u{180e}", "\u{fff9}", "\u{3164}", "\u{a0}", "\u{3000}"] {
            assert!(data(&format!("x<{hidden}/diagram>")).starts_with("x<\\"), "{hidden:?}");
            assert!(data(&format!("x<{hidden}question>")).starts_with("x<\\"), "{hidden:?}");
        }
        for sneaky in ["< /question\u{3164}>", "<Question\u{3164}>", "<question\u{3164}>", "答え<Question>"] {
            assert!(data(sneaky).contains("<\\"), "{sneaky}");
        }
        assert_eq!(data("<QUESTION> < /links> <Question> <Summary_Before> < question> <looking_At>"), "<\\QUESTION> <\\ /links> <\\Question> <\\Summary_Before> <\\ question> <\\looking_At>");
    }

    fn talk(place: Place, parent: Option<(usize, usize)>, q: &str, a: &str) -> Talk {
        Talk { a: a.into(), done: true, ..Talk::new(place, parent, None, q.into()) }
    }

    fn some() -> Vec<Talk> {
        use Place::*;
        vec![
            talk(Node(0), None, "一", "最初の答え。二つめの文。"),
            talk(Edge(1), None, "線", "線の答え。"),
            talk(Node(0), None, "二", "別の答え。"),
            talk(Node(0), Some((0, 1)), "枝", "枝の答え。"),
            talk(Node(0), Some((3, 0)), "枝の枝", "深い答え。"),
        ]
    }

    #[test]
    fn an_answer_is_parted_into_sentences() {
        assert_eq!(sentences("一つめ。二つめ！\n三つめ"), ["一つめ。", "二つめ！", "三つめ"]);
        assert_eq!(sentences("「待つ。」と言う。（補足。）終わり"), ["「待つ。」", "と言う。", "（補足。）", "終わり"]);
        assert_eq!(sentences("v1.2 is out. Yes it is"), ["v1.2 is out.", "Yes it is"]);
        assert!(sentences(" \n\n ").is_empty());
        let s = "待ち受けは lib.rs:2208 で動く。理由は #287 のとおり。";
        assert_eq!(sentences(s).concat(), s);
    }

    #[test]
    fn a_thread_is_in_the_order_it_branched() {
        let all = some();
        assert_eq!(thread(&all, Place::Node(0)), [(0, 0), (3, 1), (4, 2), (2, 0)]);
        assert_eq!(thread(&all, Place::Whole), []);
        assert_eq!(places(&all), [Place::Node(0), Place::Edge(1)]);
        assert_eq!(count(&all, Place::Node(0)), (4, false));
    }

    #[test]
    fn what_goes_with_a_question() {
        let all = some();
        let up = before(&all, Place::Node(0), Some((4, 0)));
        assert!(up.find("問：一").unwrap() < up.find("問：枝\n").unwrap() && up.contains("問：枝の枝") && !up.contains("問：二") && !up.contains("問：線"), "{up}");
        let here = before(&all, Place::Edge(1), None);
        assert!(here.contains("問：線") && !here.contains("問：一"));
    }

    #[test]
    fn removing_takes_what_grew_from_it() {
        let mut all = some();
        remove(&mut all, 3);
        assert_eq!(thread(&all, Place::Node(0)), [(0, 0), (2, 0)]);
        assert_eq!(count(&all, Place::Node(0)).0, 2);
    }

    #[test]
    fn what_was_asked_is_there_the_next_time() {
        let d = three();
        let mut all = some();
        remove(&mut all, 2);
        all.push(Talk::new(Place::Node(1), None, None, "途中".into()));
        let back = load(&d, &save(&d, &all));
        assert_eq!(thread(&back, Place::Node(0)).iter().map(|&(i, n)| (back[i].q.as_str(), n)).collect::<Vec<_>>(), [("一", 0), ("枝", 1), ("枝の枝", 2)]);
        assert_eq!(places(&back), [Place::Node(0), Place::Edge(1)]);
        assert!(back.iter().all(|t| t.done && t.asking.is_none()));
        // A place gone from the diagram, broken records
        let lost = load(&d, &json!([{"place": {"node": "nobody"}, "q": "q\u{1b}[31m", "a": "a", "parent": [7, 0]}, {"place": {"node": "c"}, "q": 3}, 5]));
        assert_eq!(lost.iter().map(|t| (t.place, t.q.as_str(), t.parent)).collect::<Vec<_>>(), [(Place::Whole, "q[31m", None), (Place::Node(2), "", None), (Place::Whole, "", None)]);
        assert!(load(&d, &json!({"not": "a list"})).is_empty());
        assert!(!load(&d, &json!([{"q": "前の版", "a": "a"}]))[0].chat, "an older version without chat was asked with ?");
        // A question sent to the conversation and awaiting its answer isn't kept either, like an answer still arriving. The summary says none came
        let sent = vec![Talk { chat: true, sent: Some("1".into()), ..Talk::new(Place::Node(1), None, None, "送った".into()) }];
        assert!(load(&d, &save(&d, &sent)).is_empty());
        assert!(markdown(&d, &sent).contains("**問** 送った（会話から）\n\n（会話に送ったが、答えは来なかった）"), "{}", markdown(&d, &sent));
    }

    #[test]
    fn a_deep_answer_drops_what_it_said_before_reading_and_is_remembered_as_deep() {
        use crate::ask::{Piece::*, given};
        let mut t = Talk::new(Place::Whole, None, None, "q".into());
        t.deep = true;
        t.asking = Some(given(vec![Text("まず読みます".into()), Reading("Read /r/a.rs".into())]));
        t.listen();
        assert_eq!((t.a.as_str(), t.reading.as_str(), t.done), ("", "Read /r/a.rs", false));
        t.asking = Some(given(vec![Text("- `a.rs:1` の答え。\n* 次。\n-1 は残す".into()), Done]));
        t.listen();
        assert_eq!((t.a.as_str(), t.done), ("a.rs:1 の答え。\n次。\n-1 は残す", true));
        // Codex's answer arrives whole. When the answer follows a preface without a tool used, the preface isn't kept
        let mut c = Talk::new(Place::Whole, None, None, "q".into());
        c.asking = Some(given(vec![Whole("確認します。\n".into()), Whole("`a.rs:1` です。".into()), Done]));
        c.listen();
        assert_eq!((c.a.as_str(), c.done), ("a.rs:1 です。", true));
        let d = three();
        let back = load(&d, &save(&d, std::slice::from_ref(&t)));
        assert!(back[0].deep && markdown(&d, &back).contains("**問** q（コードを読んで答えた）"));
    }

    #[test]
    fn a_failure_is_kept_and_shown_but_never_passed_on_as_an_answer() {
        use crate::ask::{Piece::*, given};
        let d = three();
        let mut all = vec![talk(Place::Node(0), None, "前", "前の答え。")];
        let mut t = Talk::new(Place::Node(0), None, None, "落ちた".into());
        t.asking = Some(given(vec![Failed("claude が失敗しました".into())]));
        t.listen();
        assert!(t.done && t.failed && t.a == "claude が失敗しました");
        all.push(t);
        // Quitting while one is still being answered, or waits for the conversation
        let mut half = Talk::new(Place::Node(0), None, None, "途中".into());
        half.asking = Some(given(vec![Text("半分".into())]));
        let mut sent = Talk { chat: true, sent: Some("1".into()), ..Talk::new(Place::Node(0), None, None, "送った".into()) };
        half.stop();
        sent.stop();
        assert_eq!((half.a.as_str(), half.failed, half.asking.is_none()), ("半分（答えの途中で終わった）", true, true));
        assert_eq!((sent.a.as_str(), sent.failed), ("（会話に送ったが、答えは来なかった）", true));
        all.extend([half, sent]);
        // Four failures after it don't push the last answer out
        all.push(Talk { failed: true, ..talk(Place::Node(0), None, "四つめ", "x") });
        let up = before(&all, Place::Node(0), None);
        assert!(up.contains("問：前") && !up.contains("落ちた") && !up.contains("途中") && !up.contains("送った"), "{up}");
        let up = before(&all, Place::Node(0), Some((1, 0)));
        assert!(!up.contains("落ちた"), "{up}");
        let sum = answered(&d, &all);
        assert!(sum.contains("**問** 前") && !sum.contains("落ちた") && !sum.contains("途中"), "{sum}");
        assert!(markdown(&d, &all).contains("**問** 落ちた（答えは得られなかった）\n\nclaude が失敗しました\n"), "{}", markdown(&d, &all));
        // Saved with its mark, and still a failure when read back
        let back = load(&d, &save(&d, &all));
        assert_eq!(back.iter().map(|t| (t.q.as_str(), t.failed)).collect::<Vec<_>>(), [("前", false), ("落ちた", true), ("途中", true), ("送った", true), ("四つめ", true)]);
        assert!(!before(&back, Place::Node(0), None).contains("落ちた"));
    }

    #[test]
    fn a_question_keeps_its_place_when_the_diagram_is_redrawn() {
        use Place::*;
        let d = three();
        let saved = save(&d, &[talk(Node(1), None, "箱", "a。"), talk(Edge(1), None, "線", "b。")]);
        let at = |back: &[Talk]| back.iter().map(|t| (t.place, t.lost.is_some())).collect::<Vec<_>>();
        // Redrawn with other ids: found again by name
        let mut renamed = three();
        (renamed.nodes[1].id, renamed.edges[1].key) = ("b2".into(), "x".into());
        assert_eq!(at(&load(&renamed, &saved)), [(Node(1), false), (Edge(1), false)]);
        // No longer in the diagram: under the whole one, saying where it was, and saved back as it was
        let mut gone = three();
        (gone.nodes[1].id, gone.nodes[1].label, gone.edges[1].key) = ("z".into(), "Z".into(), "x".into());
        let back = load(&gone, &saved);
        assert_eq!(at(&back), [(Whole, true), (Whole, true)]);
        assert_eq!((was(&back[0]).as_deref(), was(&back[1]).as_deref()), (Some("B"), Some("B → とても長い名前の、箱に入らない箱")));
        assert!(markdown(&gone, &back).contains("**問** 箱（元は「B」）"), "{}", markdown(&gone, &back));
        assert_eq!(at(&load(&d, &save(&gone, &back))), [(Node(1), false), (Edge(1), false)]);
    }

    #[test]
    fn read_again_while_open_the_questions_go_where_opening_again_would_put_them() {
        use Place::*;
        let d = three();
        let mut gone = three();
        (gone.nodes[1].id, gone.nodes[1].label, gone.edges[1].key) = ("z".into(), "Z".into(), "x".into());
        let mut moved = three();
        moved.nodes.swap(0, 2);
        moved.edges.swap(0, 1);
        let mut all = vec![talk(Node(1), None, "箱", "a。"), talk(Edge(1), None, "線", "b。"), talk(Node(0), None, "前", "c。"), talk(Whole, Some((0, 1)), "枝", "d。")];
        all[3].done = false; // still waiting: not saved, but moved too
        let at = |all: &[Talk]| all.iter().map(|t| (t.place, t.lost.is_some())).collect::<Vec<_>>();
        for (old, new) in [(&d, &moved), (&moved, &gone), (&gone, &d)] {
            let opened = at(&load(new, &save(old, &all)));
            redrawn(old, new, &mut all);
            assert_eq!(at(&all)[..3], opened[..], "as when opened again");
            assert_eq!(all[3].place, all[0].place, "a branch is where its answer is");
        }
        assert_eq!(at(&all), [(Node(1), false), (Edge(1), false), (Node(0), false), (Node(1), false)], "back in place once the diagram has them again");
        assert!(!all[3].done, "nothing else changes");
    }

    #[test]
    fn notes_keep_the_place_and_the_sentence_it_came_from() {
        let m = markdown(&three(), &some());
        assert!(m.contains("### 待ち受け\n") && m.contains("### B → とても長い名前の、箱に入らない箱：書く\n"), "{m}");
        assert!(m.contains("> 二つめの文。\n\n**問** 枝\n\n枝の答え。"), "{m}");
    }
}
