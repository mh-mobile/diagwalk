//! 質問と答え。図のどこについて聞いたかに結び付き、答えの中の文から枝分かれする。

use crate::ask::{Asking, Piece};
use crate::svg::Diagram;
use crate::text::{clean, flat, ja};
use crate::tr;
use serde_json::{Value, json};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

/// 一度に待つ答えの数。
pub const AT_ONCE: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Whole,
    Node(usize),
    Edge(usize),
}

pub struct Talk {
    pub place: Place,
    /// どの問答の、何番目の文から聞いたか
    pub parent: Option<(usize, usize)>,
    /// コードを開いて聞いたなら、その場所
    pub code: Option<String>,
    pub q: String,
    pub a: String,
    pub done: bool,
    pub asking: Option<Asking>,
    /// コードを読んで答えた（深く聞いた）
    pub deep: bool,
    /// 深く聞いて、いま読んでいるもの
    pub reading: String,
    /// 消した問答。番号がずれないように残す
    pub gone: bool,
    /// ? で聞いたのでなく、会話のエージェントが付けた（MCP の answer）
    pub chat: bool,
    /// 隣の会話に送った文の id。答え（MCP の answer）が来るまでは、待っている
    pub sent: Option<String>,
    /// Stays the same across saves and windows; the talk file is merged by it
    pub id: String,
    /// Was in the talk file when this window last read or wrote it (gone from it since = deleted in another window)
    pub stored: Cell<bool>,
}

impl Talk {
    pub fn new(place: Place, parent: Option<(usize, usize)>, code: Option<String>, q: String) -> Talk {
        Talk { place, parent, code, q, a: String::new(), done: false, asking: None, deep: false, reading: String::new(), gone: false, chat: false, sent: None, id: new_id(), stored: Cell::new(false) }
    }

    pub fn sentences(&self) -> Vec<String> {
        sentences(&self.a)
    }

    /// 届いた分を受け取る。
    pub fn listen(&mut self) {
        let Some(asking) = &self.asking else { return };
        while let Ok(p) = asking.rx.try_recv() {
            match p {
                Piece::Text(t) => self.a.push_str(&clean(&t).replace('`', "")),
                // ひとまとめに届く答えは、前に届いた前置きと置き換える
                Piece::Whole(t) => self.a = clean(&t).replace('`', ""),
                // 道具を使う前の前置きは、答えではない
                Piece::Reading(r) => (self.a, self.reading) = (String::new(), clean(&r)),
                Piece::Done => {
                    // 言っても箇条書きにすることがある。頭の記号だけ落とす
                    self.a = self.a.lines().map(|l| l.strip_prefix("- ").or(l.strip_prefix("* ")).unwrap_or(l)).collect::<Vec<_>>().join("\n");
                    self.done = true;
                }
                Piece::Failed(why) => {
                    self.a = flat(&why);
                    self.done = true;
                }
            }
        }
        if self.done {
            self.asking = None;
        }
    }
}

/// 文に分ける。「。」などのあとと、改行で。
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
            // 「…。」のあとの閉じ括弧は、その文に入れる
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

/// その場所の問答を、枝分かれの順に。(番号, 深さ)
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

/// 質問のある場所を、聞いた順に。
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

/// その問答と、そこから枝分かれしたものを消す。
pub fn remove(all: &mut [Talk], n: usize) {
    all[n].gone = true;
    all[n].asking = None;
    for i in 0..all.len() {
        if !all[i].gone && all[i].parent.is_some_and(|p| p.0 == n) {
            remove(all, i);
        }
    }
}

/// 質問に添える、それまでの問答。枝なら元の問答から順に、そうでなければ同じ場所の最近のもの。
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
        list = (0..all.len()).filter(|&i| !all[i].gone && all[i].place == place).collect();
        list = list.split_off(list.len().saturating_sub(4));
    }
    let (q, a) = tr!(("問：", "答："), ("Q: ", "A: "));
    list.iter().map(|&i| format!("{q}{}\n{a}{}\n", all[i].q, all[i].a)).collect()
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

/// 問答を Markdown に。枝は引用でつなぐ。
pub fn markdown(d: &Diagram, all: &[Talk]) -> String {
    let mut out = String::new();
    for place in places(all) {
        out += &format!("### {}\n\n", name(d, place));
        for (i, _) in thread(all, place) {
            let t = &all[i];
            if let Some((p, s)) = t.parent
                && let Some(quote) = all[p].sentences().get(s) {
                    out += &format!("> {quote}\n\n");
                }
            let code = t.code.as_ref().map_or(String::new(), |c| if ja() { format!("（{c}）") } else { format!(" ({c})") }) + if t.deep { tr!("（コードを読んで答えた）", " (answered after reading the code)") } else { "" }
                + if t.chat { tr!("（会話から）", " (from the conversation)") } else { "" };
            let cut = match (t.done, &t.sent) {
                (true, _) => "",
                (false, Some(_)) => tr!("（会話に送ったが、答えは来なかった）", " (sent to the conversation; no answer came)"),
                (false, None) => tr!("（答えの途中で終わった）", " (stopped before the answer was done)"),
            };
            out += &format!("**{}** {}{code}\n\n{}{cut}\n\n", tr!("問", "Q"), t.q, t.a);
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

/// 次に開いたときのために。場所は名前で覚える（番号は、図を直すと変わる）。
pub fn save(d: &Diagram, all: &[Talk]) -> Value {
    let kept = |i: usize| !all[i].gone && all[i].done;
    let list: Vec<Value> = (0..all.len())
        .filter(|&i| kept(i))
        .map(|i| {
            let t = &all[i];
            let place = match t.place {
                Place::Whole => json!({}),
                Place::Node(n) => json!({"node": d.nodes[n].id}),
                Place::Edge(n) => json!({"edge": d.edges[n].key}),
            };
            let parent = t.parent.filter(|p| kept(p.0)).map(|(p, s)| json!([all[p].id, s]));
            json!({"id": t.id, "place": place, "parent": parent, "code": t.code, "deep": t.deep, "chat": t.chat, "q": t.q, "a": t.a})
        })
        .collect();
    Value::Array(list)
}

/// What to write to a talk file that now holds `disk` (another window may have written it since):
/// its items stay in their order, this window's deletions are taken out (with what grew from them),
/// this window's items replace theirs and new ones go at the end. An item this window wrote or read
/// before but the file no longer has was deleted in another window, and isn't put back.
pub fn merge(d: &Diagram, all: &[Talk], disk: &[Value]) -> Vec<Value> {
    let mut mine: HashMap<String, Value> = HashMap::new();
    let mut order = vec![];
    for v in save(d, all).as_array().into_iter().flatten() {
        order.push(saved_id(v, 0));
        mine.insert(saved_id(v, 0), v.clone());
    }
    let gone: HashSet<&str> = all.iter().filter(|t| t.gone).map(|t| t.id.as_str()).collect();
    let mut dropped: HashSet<String> = HashSet::new();
    let mut out = vec![];
    for n in 0..disk.len() {
        let (id, parent) = (saved_id(&disk[n], n), saved_parent(disk, n));
        if gone.contains(id.as_str()) || parent.as_ref().is_some_and(|p| dropped.contains(&p.0)) {
            dropped.insert(id);
            continue;
        }
        let mut v = mine.remove(&id).unwrap_or_else(|| disk[n].clone());
        // Write the old form in the new one: an id, and the parent by id
        v["id"] = json!(id);
        v["parent"] = parent.map_or(Value::Null, |(p, s)| json!([p, s]));
        out.push(v);
    }
    let stored: HashSet<&str> = all.iter().filter(|t| t.stored.get()).map(|t| t.id.as_str()).collect();
    for id in order {
        if let Some(v) = mine.remove(&id) {
            let parent = v["parent"][0].as_str().unwrap_or("");
            if !stored.contains(id.as_str()) && !dropped.contains(parent) {
                out.push(v);
            }
        }
    }
    let written: HashSet<String> = out.iter().enumerate().map(|(n, v)| saved_id(v, n)).collect();
    for t in all {
        // A deleted item that comes back (undo) is new again; one skipped above stays known
        t.stored.set(written.contains(&t.id) || (t.stored.get() && !t.gone));
    }
    out
}

pub fn load(d: &Diagram, saved: &Value) -> Vec<Talk> {
    let list = saved.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let text = |v: &Value| v.as_str().map(clean);
    let mut out: Vec<Talk> = vec![];
    for (n, v) in list.iter().enumerate() {
        let at = &v["place"];
        let place = if let Some(id) = at["node"].as_str() {
            d.nodes.iter().position(|n| n.id == id).map(Place::Node)
        } else if let Some(key) = at["edge"].as_str() {
            d.edges.iter().position(|e| e.key == key).map(Place::Edge)
        } else {
            Some(Place::Whole)
        };
        // 図から消えた場所の問答は、全体に付ける
        let parent = saved_parent(list, n).and_then(|(id, s)| Some((out.iter().position(|t| t.id == id)?, s)));
        let place = parent.map_or(place.unwrap_or(Place::Whole), |p| out[p.0].place);
        let t = Talk { a: text(&v["a"]).unwrap_or_default(), done: true, deep: v["deep"] == true, chat: v["chat"] == true, id: saved_id(v, n), ..Talk::new(place, parent, text(&v["code"]), text(&v["q"]).unwrap_or_default()) };
        t.stored.set(true);
        out.push(t);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::svg::tests::three;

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
        // 図から消えた場所、壊れた記録
        let lost = load(&d, &json!([{"place": {"node": "nobody"}, "q": "q\u{1b}[31m", "a": "a", "parent": [7, 0]}, {"place": {"node": "c"}, "q": 3}, 5]));
        assert_eq!(lost.iter().map(|t| (t.place, t.q.as_str(), t.parent)).collect::<Vec<_>>(), [(Place::Whole, "q[31m", None), (Place::Node(2), "", None), (Place::Whole, "", None)]);
        assert!(load(&d, &json!({"not": "a list"})).is_empty());
        assert!(!load(&d, &json!([{"q": "前の版", "a": "a"}]))[0].chat, "chat のない前の版は、? で聞いたもの");
        // 会話に送って答えを待っている問いも、答えの途中と同じく残さない。まとめには、来なかったと書く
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
        // Codex はひとまとめに届く。道具を使わずに前置きのあと答えが来ても、前置きは残らない
        let mut c = Talk::new(Place::Whole, None, None, "q".into());
        c.asking = Some(given(vec![Whole("確認します。\n".into()), Whole("`a.rs:1` です。".into()), Done]));
        c.listen();
        assert_eq!((c.a.as_str(), c.done), ("a.rs:1 です。", true));
        let d = three();
        let back = load(&d, &save(&d, std::slice::from_ref(&t)));
        assert!(back[0].deep && markdown(&d, &back).contains("**問** q（コードを読んで答えた）"));
    }

    #[test]
    fn notes_keep_the_place_and_the_sentence_it_came_from() {
        let m = markdown(&three(), &some());
        assert!(m.contains("### 待ち受け\n") && m.contains("### B → とても長い名前の、箱に入らない箱：書く\n"), "{m}");
        assert!(m.contains("> 二つめの文。\n\n**問** 枝\n\n枝の答え。"), "{m}");
    }
}
